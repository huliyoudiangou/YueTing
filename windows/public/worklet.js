/* HiSound PCM DSP AudioWorklet processor, ported from Android HiSoundAudioProcessor.kt.
 * Plain JS (copied verbatim to dist/worklet.js by Vite). Real-time safe: no per-block allocations.
 */
(function () {
  'use strict';

  var PI = Math.PI;
  var TWO_PI = Math.PI * 2;

  function Biquad() {
    this.b0 = 1; this.b1 = 0; this.b2 = 0; this.a1 = 0; this.a2 = 0;
    this.zl1 = 0; this.zl2 = 0; this.zr1 = 0; this.zr2 = 0;
  }
  Biquad.prototype.resetState = function () {
    this.zl1 = 0; this.zl2 = 0; this.zr1 = 0; this.zr2 = 0;
  };
  Biquad.prototype.setNormalized = function (nb0, nb1, nb2, na0, na1, na2) {
    var inv = 1 / Math.max(Math.abs(na0), 1e-12);
    this.b0 = nb0 * inv;
    this.b1 = nb1 * inv;
    this.b2 = nb2 * inv;
    this.a1 = na1 * inv;
    this.a2 = na2 * inv;
  };
  Biquad.prototype.setHighPass = function (fs, freq, q) {
    var w0 = TWO_PI * Math.min(freq, fs * 0.45) / fs;
    var c = Math.cos(w0);
    var alpha = Math.sin(w0) / (2 * q);
    this.setNormalized(
      (1 + c) * 0.5, -(1 + c), (1 + c) * 0.5,
      1 + alpha, -2 * c, 1 - alpha
    );
  };
  Biquad.prototype.setLowPass = function (fs, freq, q) {
    var w0 = TWO_PI * Math.min(freq, fs * 0.45) / fs;
    var c = Math.cos(w0);
    var alpha = Math.sin(w0) / (2 * q);
    this.setNormalized(
      (1 - c) * 0.5, 1 - c, (1 - c) * 0.5,
      1 + alpha, -2 * c, 1 - alpha
    );
  };
  Biquad.prototype.setPeaking = function (fs, freq, q, gainDb) {
    var a = Math.pow(10, gainDb / 40);
    var w0 = TWO_PI * Math.min(freq, fs * 0.45) / fs;
    var c = Math.cos(w0);
    var alpha = Math.sin(w0) / (2 * q);
    this.setNormalized(
      1 + alpha * a, -2 * c, 1 - alpha * a,
      1 + alpha / a, -2 * c, 1 - alpha / a
    );
  };
  Biquad.prototype.setLowShelf = function (fs, freq, q, gainDb) {
    var a = Math.pow(10, gainDb / 40);
    var w0 = TWO_PI * Math.min(freq, fs * 0.45) / fs;
    var c = Math.cos(w0);
    var alpha = Math.sin(w0) / (2 * q);
    var tsa = 2 * Math.sqrt(a) * alpha;
    this.setNormalized(
      a * ((a + 1) - (a - 1) * c + tsa),
      2 * a * ((a - 1) - (a + 1) * c),
      a * ((a + 1) - (a - 1) * c - tsa),
      (a + 1) + (a - 1) * c + tsa,
      -2 * ((a - 1) + (a + 1) * c),
      (a + 1) + (a - 1) * c - tsa
    );
  };
  Biquad.prototype.setHighShelf = function (fs, freq, q, gainDb) {
    var a = Math.pow(10, gainDb / 40);
    var w0 = TWO_PI * Math.min(freq, fs * 0.45) / fs;
    var c = Math.cos(w0);
    var alpha = Math.sin(w0) / (2 * q);
    var tsa = 2 * Math.sqrt(a) * alpha;
    this.setNormalized(
      a * ((a + 1) + (a - 1) * c + tsa),
      -2 * a * ((a - 1) + (a + 1) * c),
      a * ((a + 1) - (a - 1) * c - tsa),
      (a + 1) - (a - 1) * c + tsa,
      2 * ((a - 1) - (a + 1) * c),
      (a + 1) - (a - 1) * c - tsa
    );
  };

  function softLimit(x) {
    var ax = x < 0 ? -x : x;
    if (ax <= 0.88) return x;
    var excess = (ax - 0.88) / 0.12;
    var compressed = 0.88 + 0.12 * Math.tanh(excess);
    return x >= 0 ? compressed : -compressed;
  }

  class HiSoundProcessor extends AudioWorkletProcessor {
    static get parameterDescriptors() {
      return [];
    }

    constructor() {
      super();
      this.mode = 'off';
      this.strength = 50;
      this.active = false;

      this.appliedMode = '';
      this.appliedStrength = -1;
      this.currentSampleRate = sampleRate;
      this.bypassMix = 1; // 1 = pure dry passthrough, 0 = full processed

      this.filters = [new Biquad(), new Biquad(), new Biquad(), new Biquad()];
      this.activeFilterCount = 0;
      this.exciterHpf = new Biquad();

      this.haasBuf = new Float32Array(1);
      this.revBuf0 = new Float32Array(1);
      this.revBuf1 = new Float32Array(1);
      this.revBuf2 = new Float32Array(1);
      this.revBuf3 = new Float32Array(1);

      this.configurePreset(this.mode, this.strength);
      this.allocateDelayLines(this.currentSampleRate);
      this.resetDelayState();

      var self = this;
      this.port.onmessage = function (event) {
        var data = event.data || {};
        if (data.type === 'reset') {
          self.resetDelayState();
          return;
        }
        if (typeof data.mode === 'string') self.mode = data.mode;
        else if (typeof data.preset === 'string') self.mode = data.preset;
        if (typeof data.strength === 'number' && isFinite(data.strength)) {
          self.strength = Math.max(0, Math.min(100, data.strength));
        } else if (typeof data.value === 'number' && data.key === 'strength') {
          self.strength = Math.max(0, Math.min(100, data.value));
        }
        if (typeof data.active === 'boolean') self.active = data.active;
      };
      if (this.port.start) this.port.start();
    }

    allocateDelayLines(fs) {
      this.haasBuf = new Float32Array(Math.max(16, Math.floor(fs * 0.011)));
      this.revBuf0 = new Float32Array(Math.max(64, Math.floor(fs * 0.0487)));
      this.revBuf1 = new Float32Array(Math.max(80, Math.floor(fs * 0.0641)));
      this.revBuf2 = new Float32Array(Math.max(96, Math.floor(fs * 0.0829)));
      this.revBuf3 = new Float32Array(Math.max(120, Math.floor(fs * 0.1069)));
      this.haasPos = 0;
      this.revIdx0 = 0; this.revIdx1 = 0; this.revIdx2 = 0; this.revIdx3 = 0;
      this.updateReverbLengths();
    }

    updateReverbLengths() {
      var s = Math.max(0.25, Math.min(1.0, this.reverbScale));
      var s0 = this.revBuf0.length, s1 = this.revBuf1.length;
      var s2 = this.revBuf2.length, s3 = this.revBuf3.length;
      this.revLen0 = Math.min(s0, Math.max(32, Math.floor(s0 * s)));
      this.revLen1 = Math.min(s1, Math.max(48, Math.floor(s1 * s)));
      this.revLen2 = Math.min(s2, Math.max(64, Math.floor(s2 * s)));
      this.revLen3 = Math.min(s3, Math.max(80, Math.floor(s3 * s)));
      if (this.haasPos >= this.haasBuf.length) this.haasPos = 0;
      if (this.revIdx0 >= this.revLen0) this.revIdx0 = 0;
      if (this.revIdx1 >= this.revLen1) this.revIdx1 = 0;
      if (this.revIdx2 >= this.revLen2) this.revIdx2 = 0;
      if (this.revIdx3 >= this.revLen3) this.revIdx3 = 0;
    }

    resetDelayState() {
      for (var i = 0; i < 4; i++) this.filters[i].resetState();
      this.exciterHpf.resetState();
      this.haasBuf.fill(0);
      this.revBuf0.fill(0);
      this.revBuf1.fill(0);
      this.revBuf2.fill(0);
      this.revBuf3.fill(0);
      this.haasPos = 0;
      this.revIdx0 = 0; this.revIdx1 = 0; this.revIdx2 = 0; this.revIdx3 = 0;
      this.revLp0 = 0; this.revLp1 = 0; this.revLp2 = 0; this.revLp3 = 0;
      this.rmsSq = 0.01;
      this.currentGain = 1;
      this.gateEnv = 0.05;
      this.gateGain = 1;
      this.brownState = 0;
      if (this.rngState === undefined) this.rngState = 0x12345678;
    }

    configurePreset(mode, strength) {
      var prevMode = this.appliedMode;
      this.appliedMode = mode;
      this.appliedStrength = strength;
      var level = Math.max(0, Math.min(100, strength)) / 100;
      var fs = sampleRate;
      var f0 = this.filters[0], f1 = this.filters[1], f2 = this.filters[2], f3 = this.filters[3];

      this.activeFilterCount = 0;
      this.stereoWidth = 1;
      this.haasMix = 0;
      this.reverbWet = 0;
      this.reverbDecay = 0.45;
      this.reverbDamp = 0.28;
      this.reverbScale = 0.55;
      this.warmthDrive = 0;
      this.makeupGain = 1;
      this.loudnessAmount = 0;
      this.denoiseAmount = 0;
      this.exciterAmount = 0;
      this.alphaWaveMix = 0;
      this.vinylCrackle = 0;
      this.tapeHiss = 0;
      this.cafeNoise = 0;

      switch (mode) {
        case 'sleep':
          f0.setLowShelf(fs, 160, 0.707, 4.0 * level);
          f1.setPeaking(fs, 2800, 0.9, -3.5 * level);
          f2.setHighShelf(fs, 4200, 0.707, -8.5 * level);
          this.activeFilterCount = 3;
          this.loudnessAmount = 0.45 * level;
          this.makeupGain = 1 - 0.06 * level;
          break;
        case 'cinema':
          f0.setLowShelf(fs, 90, 0.75, 6.0 * level);
          f1.setPeaking(fs, 2200, 1.2, 4.0 * level);
          f2.setHighShelf(fs, 7500, 0.707, 2.5 * level);
          this.activeFilterCount = 3;
          this.stereoWidth = 1 + 0.95 * level;
          this.haasMix = 0.18 * level;
          this.reverbScale = 0.62;
          this.reverbWet = 0.36 * level;
          this.reverbDecay = 0.58;
          this.reverbDamp = 0.30;
          break;
        case 'denoise':
          f0.setHighPass(fs, 95, 0.707);
          f1.setPeaking(fs, 2400, 1.0, 2.5 * level);
          f2.setLowPass(fs, 9500 - 2500 * level, 0.707);
          this.activeFilterCount = 3;
          this.denoiseAmount = 0.95 * level;
          break;
        case 'valley':
          f0.setHighPass(fs, 120, 0.707);
          f1.setHighShelf(fs, 5000, 0.707, 2.0 * level);
          this.activeFilterCount = 2;
          this.stereoWidth = 1 + 1.1 * level;
          this.reverbScale = 1.0;
          this.reverbWet = 0.48 * level;
          this.reverbDecay = 0.74;
          this.reverbDamp = 0.18;
          break;
        case 'surround':
          f0.setLowShelf(fs, 110, 0.707, 3.0 * level);
          f1.setHighShelf(fs, 6500, 0.707, 3.2 * level);
          this.activeFilterCount = 2;
          this.stereoWidth = 1 + 1.35 * level;
          this.haasMix = 0.25 * level;
          this.reverbScale = 0.48;
          this.reverbWet = 0.24 * level;
          this.reverbDecay = 0.46;
          this.reverbDamp = 0.26;
          break;
        case 'vocal':
          f0.setHighPass(fs, 110, 0.707);
          f1.setPeaking(fs, 280, 1.0, -4.5 * level);
          f2.setPeaking(fs, 2600, 1.1, 7.5 * level);
          f3.setHighShelf(fs, 5800, 0.707, 4.0 * level);
          this.activeFilterCount = 4;
          this.loudnessAmount = 0.28 * level;
          this.makeupGain = 1 + 0.18 * level;
          break;
        case 'fast_pace':
          f0.setHighPass(fs, 100, 0.707);
          f1.setPeaking(fs, 2500, 1.1, 4.0 * level);
          this.activeFilterCount = 2;
          this.makeupGain = 1 + 0.08 * level;
          break;
        case 'restore':
          f0.setHighPass(fs, 65, 0.707);
          f1.setPeaking(fs, 3200, 0.9, 3.5 * level);
          f2.setHighShelf(fs, 6500, 0.707, 6.5 * level);
          this.activeFilterCount = 3;
          this.exciterHpf.setHighPass(fs, 3200, 0.707);
          this.exciterAmount = 0.45 * level;
          this.makeupGain = 1 + 0.08 * level;
          break;
        case 'live':
          f0.setLowShelf(fs, 100, 0.707, 5.5 * level);
          f1.setPeaking(fs, 1800, 1.0, 3.0 * level);
          f2.setHighShelf(fs, 7000, 0.707, 4.0 * level);
          this.activeFilterCount = 3;
          this.stereoWidth = 1 + 1.2 * level;
          this.haasMix = 0.22 * level;
          this.reverbScale = 0.72;
          this.reverbWet = 0.34 * level;
          this.reverbDecay = 0.56;
          this.reverbDamp = 0.20;
          break;
        case 'loudness':
          f0.setHighPass(fs, 75, 0.707);
          f1.setPeaking(fs, 2400, 1.0, 2.5 * level);
          this.activeFilterCount = 2;
          this.loudnessAmount = 0.95 * level;
          this.makeupGain = 1 + 0.12 * level;
          break;
        case 'pure_vocal':
          f0.setHighPass(fs, 170, 0.707);
          f1.setPeaking(fs, 2200, 0.9, 6.5 * level);
          f2.setLowPass(fs, 6800, 0.707);
          this.activeFilterCount = 3;
          this.stereoWidth = 1 - 0.85 * level;
          this.denoiseAmount = 0.35 * level;
          this.makeupGain = 1 + 0.15 * level;
          break;
        case 'bass':
          f0.setLowShelf(fs, 85, 0.75, 11.5 * level);
          f1.setPeaking(fs, 165, 1.0, 4.5 * level);
          f2.setHighShelf(fs, 5000, 0.707, -2.5 * level);
          this.activeFilterCount = 3;
          this.warmthDrive = 0.45 * level;
          this.makeupGain = 1 - 0.08 * level;
          break;
        case 'suspense':
          f0.setLowShelf(fs, 85, 0.75, 8.0 * level);
          f1.setPeaking(fs, 550, 0.9, -4.0 * level);
          f2.setHighShelf(fs, 4800, 0.707, 4.5 * level);
          this.activeFilterCount = 3;
          this.stereoWidth = 1 + 1.25 * level;
          this.haasMix = 0.24 * level;
          this.reverbScale = 0.88;
          this.reverbWet = 0.42 * level;
          this.reverbDecay = 0.68;
          this.reverbDamp = 0.14;
          break;
        case 'lyrical':
          f0.setLowShelf(fs, 140, 0.707, 4.5 * level);
          f1.setPeaking(fs, 1600, 1.0, 2.5 * level);
          f2.setHighShelf(fs, 5500, 0.707, -3.5 * level);
          this.activeFilterCount = 3;
          this.reverbScale = 0.42;
          this.reverbWet = 0.18 * level;
          this.reverbDecay = 0.42;
          this.reverbDamp = 0.40;
          this.warmthDrive = 0.25 * level;
          break;
        case 'alpha_wave':
          f0.setLowShelf(fs, 150, 0.707, 3.0 * level);
          f1.setHighShelf(fs, 4500, 0.707, -5.5 * level);
          this.activeFilterCount = 2;
          this.alphaWaveMix = 0.032 * level;
          this.reverbScale = 0.45;
          this.reverbWet = 0.14 * level;
          this.reverbDecay = 0.40;
          break;
        case 'gallery':
          f0.setHighPass(fs, 90, 0.707);
          f1.setPeaking(fs, 3200, 1.0, 3.5 * level);
          f2.setHighShelf(fs, 7000, 0.707, 3.5 * level);
          this.activeFilterCount = 3;
          this.stereoWidth = 1 + 0.85 * level;
          this.reverbScale = 0.66;
          this.reverbWet = 0.30 * level;
          this.reverbDecay = 0.54;
          this.reverbDamp = 0.15;
          break;
        case 'cafe':
          f0.setLowShelf(fs, 160, 0.707, 3.8 * level);
          f1.setHighShelf(fs, 4500, 0.707, -3.5 * level);
          this.activeFilterCount = 2;
          this.reverbScale = 0.36;
          this.reverbWet = 0.16 * level;
          this.reverbDecay = 0.36;
          this.reverbDamp = 0.44;
          this.cafeNoise = 0.028 * level;
          break;
        case 'library':
          f0.setHighPass(fs, 110, 0.707);
          f1.setPeaking(fs, 2000, 1.0, 3.0 * level);
          f2.setHighShelf(fs, 5000, 0.707, -4.0 * level);
          this.activeFilterCount = 3;
          this.stereoWidth = 1 - 0.3 * level;
          this.denoiseAmount = 0.4 * level;
          this.cafeNoise = 0.012 * level;
          break;
        case 'vinyl':
          f0.setLowShelf(fs, 150, 0.707, 5.0 * level);
          f1.setHighShelf(fs, 3200, 0.707, -9.0 * level);
          this.activeFilterCount = 2;
          this.warmthDrive = 0.65 * level;
          this.vinylCrackle = 0.22 * level;
          this.makeupGain = 1 + 0.06 * level;
          break;
        case 'tape':
          f0.setHighPass(fs, 130, 0.707);
          f1.setPeaking(fs, 1100, 0.85, 4.5 * level);
          f2.setLowPass(fs, 6200 - 1500 * level, 0.707);
          this.activeFilterCount = 3;
          this.warmthDrive = 0.80 * level;
          this.tapeHiss = 0.008 * level;
          this.makeupGain = 1 + 0.08 * level;
          break;
        case 'off':
        case 'none':
        default:
          this.appliedMode = 'off';
          break;
      }

      this.updateReverbLengths();
      if (prevMode !== this.appliedMode) {
        for (var i = 0; i < 4; i++) this.filters[i].resetState();
        this.exciterHpf.resetState();
      }
    }

    nextNoise() {
      var x = this.rngState | 0;
      x = (x ^ (x << 13)) | 0;
      x = (x ^ (x >>> 17)) | 0;
      x = (x ^ (x << 5)) | 0;
      this.rngState = x;
      return ((x >>> 8) * (2 / 16777216)) - 1;
    }

    process(inputs, outputs) {
      var output = outputs[0];
      if (!output || output.length === 0) return true;
      var n = output[0].length;
      var input = inputs[0];

      if (sampleRate !== this.currentSampleRate) {
        this.currentSampleRate = sampleRate;
        this.allocateDelayLines(sampleRate);
        this.appliedStrength = -1;
      }

      var mode = this.mode;
      var strength = this.strength;
      var neutral = !this.active || mode === 'off' || mode === 'none' || mode === '' ||
        strength <= 0 || this.isUnknownMode(mode);

      if (!input || input.length === 0) {
        for (var zc = 0; zc < output.length; zc++) output[zc].fill(0, 0, n);
        return true;
      }

      // Pure dry fast path: zero CPU, bit-exact passthrough.
      if (neutral && this.bypassMix >= 1) {
        this.bypassMix = 1;
        for (var oc = 0; oc < output.length; oc++) {
          var src = input[oc] || input[0];
          output[oc].set(src);
        }
        return true;
      }

      if (mode !== this.appliedMode || strength !== this.appliedStrength || sampleRate !== this.currentSampleRate) {
        this.configurePreset(mode, strength);
      }

      var fL = this.filters;
      var filterCount = this.activeFilterCount;
      var useDenoise = this.denoiseAmount > 0.001;
      var useExciter = this.exciterAmount > 0.001;
      var useSpatial = this.haasMix > 0.001 || Math.abs(this.stereoWidth - 1) > 0.001;
      var useReverb = this.reverbWet > 0.001;
      var useWarmth = this.warmthDrive > 0.001;
      var useLoudness = this.loudnessAmount > 0.001;
      var useAlpha = this.alphaWaveMix > 0.0001;
      var useTexture = this.vinylCrackle > 0.0001 || this.tapeHiss > 0.0001 || this.cafeNoise > 0.0001;

      var denoiseAmount = this.denoiseAmount;
      var exciterAmount = this.exciterAmount;
      var stereoWidth = this.stereoWidth;
      var haasMix = this.haasMix;
      var warmthDrive = this.warmthDrive;
      var loudnessAmount = this.loudnessAmount;
      var alphaWaveMix = this.alphaWaveMix;
      var vinylCrackle = this.vinylCrackle;
      var tapeHiss = this.tapeHiss;
      var cafeNoise = this.cafeNoise;
      var gain = this.makeupGain;

      var haasBuf = this.haasBuf, haasPos = this.haasPos, hLen = haasBuf.length;
      var r0 = this.revBuf0, r1 = this.revBuf1, r2 = this.revBuf2, r3 = this.revBuf3;
      var r0Len = this.revLen0, r1Len = this.revLen1, r2Len = this.revLen2, r3Len = this.revLen3;
      var i0 = this.revIdx0, i1 = this.revIdx1, i2 = this.revIdx2, i3 = this.revIdx3;
      var lp0 = this.revLp0, lp1 = this.revLp1, lp2 = this.revLp2, lp3 = this.revLp3;
      var decay = this.reverbDecay;
      var dampKeep = 1 - this.reverbDamp, dampPrev = this.reverbDamp;
      var wet = this.reverbWet, dry = 1 - wet * 0.35;
      var rmsSq = this.rmsSq, currentGain = this.currentGain;
      var gateEnv = this.gateEnv, gateGain = this.gateGain;
      var alphaPhaseL = this.alphaPhaseL || 0, alphaPhaseR = this.alphaPhaseR || 0;
      var alphaStepL = TWO_PI * 200 / sampleRate, alphaStepR = TWO_PI * 210 / sampleRate;
      var brownState = this.brownState || 0;
      var bypassMix = this.bypassMix;
      var bypassTarget = neutral ? 1 : 0;
      var fadeStep = 1 / 128;

      var inL = input[0];
      var inR = input.length > 1 ? input[1] : input[0];
      var outL = output[0];
      var outR = output.length > 1 ? output[1] : output[0];

      for (var i = 0; i < n; i++) {
        if (bypassMix < bypassTarget) bypassMix = Math.min(bypassTarget, bypassMix + fadeStep);
        else if (bypassMix > bypassTarget) bypassMix = Math.max(bypassTarget, bypassMix - fadeStep);

        var dryL = inL[i];
        var dryR = inR[i];
        var left = dryL, right = dryR;

        if (bypassMix < 1) {
          // 1. Adaptive soft noise gate
          if (useDenoise) {
            var peak = Math.max(Math.abs(left), Math.abs(right));
            var eAlpha = peak > gateEnv ? 0.04 : 0.0012;
            gateEnv += eAlpha * (peak - gateEnv);
            var threshold = 0.014 + 0.016 * denoiseAmount;
            var target;
            if (gateEnv >= threshold) {
              target = 1;
            } else {
              var ratio = Math.max(0, Math.min(1, gateEnv / threshold));
              var floor = 1 - 0.85 * denoiseAmount;
              target = floor + (1 - floor) * ratio * ratio;
            }
            var gAlpha = target > gateGain ? 0.025 : 0.003;
            gateGain += gAlpha * (target - gateGain);
            left *= gateGain;
            right *= gateGain;
          }

          // 2. Cascaded Biquad EQ filters (Direct Form II Transposed)
          for (var k = 0; k < filterCount; k++) {
            var bq = fL[k];
            var yl = bq.b0 * left + bq.zl1;
            bq.zl1 = bq.b1 * left - bq.a1 * yl + bq.zl2;
            bq.zl2 = bq.b2 * left - bq.a2 * yl;
            left = yl;
            var yr = bq.b0 * right + bq.zr1;
            bq.zr1 = bq.b1 * right - bq.a1 * yr + bq.zr2;
            bq.zr2 = bq.b2 * right - bq.a2 * yr;
            right = yr;
          }

          // 3. High-frequency harmonic exciter
          if (useExciter) {
            var bqE = this.exciterHpf;
            var hiL = bqE.b0 * left + bqE.zl1;
            bqE.zl1 = bqE.b1 * left - bqE.a1 * hiL + bqE.zl2;
            bqE.zl2 = bqE.b2 * left - bqE.a2 * hiL;
            left += (Math.tanh(hiL * 2.8) - hiL * 0.4) * exciterAmount;
            var hiR = bqE.b0 * right + bqE.zr1;
            bqE.zr1 = bqE.b1 * right - bqE.a1 * hiR + bqE.zr2;
            bqE.zr2 = bqE.b2 * right - bqE.a2 * hiR;
            right += (Math.tanh(hiR * 2.8) - hiR * 0.4) * exciterAmount;
          }

          // 4. Warmth / soft harmonic saturation
          if (useWarmth) {
            var drv = 1 + warmthDrive, inv = 1 / drv;
            left = Math.tanh(left * drv) * inv;
            right = Math.tanh(right * drv) * inv;
          }

          // 5. Mid/Side Stereo Widener + Haas spatial tap
          if (useSpatial) {
            var mid = 0.5 * (left + right);
            var side = 0.5 * (left - right) * stereoWidth;
            if (haasMix > 0.001) {
              var delayed = haasBuf[haasPos];
              haasBuf[haasPos] = mid;
              haasPos++;
              if (haasPos >= hLen) haasPos = 0;
              left = mid + side + delayed * haasMix;
              right = mid - side - delayed * haasMix;
            } else {
              left = mid + side;
              right = mid - side;
            }
          }

          // 6. Tunable 4-line FDN Reverb
          if (useReverb) {
            var monoIn = 0.5 * (left + right);
            var d0 = r0[i0], d1 = r1[i1], d2 = r2[i2], d3 = r3[i3];
            lp0 = d0 * dampKeep + lp0 * dampPrev;
            lp1 = d1 * dampKeep + lp1 * dampPrev;
            lp2 = d2 * dampKeep + lp2 * dampPrev;
            lp3 = d3 * dampKeep + lp3 * dampPrev;
            var fb = 0.5 * decay;
            r0[i0] = monoIn + (lp0 + lp1 + lp2 + lp3) * fb;
            r1[i1] = monoIn + (lp0 - lp1 + lp2 - lp3) * fb;
            r2[i2] = monoIn + (lp0 + lp1 - lp2 - lp3) * fb;
            r3[i3] = monoIn + (lp0 - lp1 - lp2 + lp3) * fb;
            if (++i0 >= r0Len) i0 = 0;
            if (++i1 >= r1Len) i1 = 0;
            if (++i2 >= r2Len) i2 = 0;
            if (++i3 >= r3Len) i3 = 0;
            left = left * dry + ((d0 + d2) * 0.5) * wet;
            right = right * dry + ((d1 + d3) * 0.5) * wet;
          }

          // 7. Real-time RMS compressor / leveler
          if (useLoudness) {
            var energy = 0.5 * (left * left + right * right);
            var aLoud = energy > rmsSq ? 0.004 : 0.0005;
            rmsSq += aLoud * (energy - rmsSq);
            var rms = Math.sqrt(Math.max(rmsSq, 1e-6));
            var desired = rms > 0.008 ? Math.min(1 + 2.4 * loudnessAmount, Math.max(0.65, 0.22 / rms)) : 1;
            var blended = 1 + (desired - 1) * loudnessAmount;
            currentGain += (blended < currentGain ? 0.012 : 0.0015) * (blended - currentGain);
            left *= currentGain;
            right *= currentGain;
          }

          // 8. Binaural 10Hz alpha carrier
          if (useAlpha) {
            left += Math.sin(alphaPhaseL) * alphaWaveMix;
            right += Math.sin(alphaPhaseR) * alphaWaveMix;
            alphaPhaseL += alphaStepL;
            alphaPhaseR += alphaStepR;
            if (alphaPhaseL > TWO_PI) alphaPhaseL -= TWO_PI;
            if (alphaPhaseR > TWO_PI) alphaPhaseR -= TWO_PI;
          }

          // 9. Analog textures
          if (useTexture) {
            var nVal = this.nextNoise();
            if (tapeHiss > 0.0001) {
              var hiss = nVal * tapeHiss;
              left += hiss;
              right += hiss;
            }
            if (cafeNoise > 0.0001) {
              brownState = Math.max(-1, Math.min(1, brownState * 0.985 + nVal * 0.08));
              var bed = brownState * cafeNoise;
              left += bed;
              right += bed;
            }
            if (vinylCrackle > 0.0001 && nVal > 0.9985) {
              var pop = (nVal - 0.9985) * 180 * vinylCrackle;
              left += pop;
              right += pop * 0.7;
            }
          }

          left = softLimit(left * gain);
          right = softLimit(right * gain);
        }

        var finalL = left * (1 - bypassMix) + dryL * bypassMix;
        var finalR = right * (1 - bypassMix) + dryR * bypassMix;
        if (!isFinite(finalL) || !isFinite(finalR)) {
          finalL = dryL; finalR = dryR;
          if (!isFinite(finalL) || !isFinite(finalR)) { finalL = 0; finalR = 0; }
          this.resetDelayState();
        }
        outL[i] = finalL;
        if (output.length > 1) outR[i] = finalR;
        for (var extra = 2; extra < output.length; extra++) {
          output[extra][i] = extra % 2 === 0 ? finalL : finalR;
        }
      }

      this.bypassMix = bypassMix;
      this.haasPos = haasPos;
      this.revIdx0 = i0; this.revIdx1 = i1; this.revIdx2 = i2; this.revIdx3 = i3;
      this.revLp0 = lp0; this.revLp1 = lp1; this.revLp2 = lp2; this.revLp3 = lp3;
      this.rmsSq = rmsSq; this.currentGain = currentGain;
      this.gateEnv = gateEnv; this.gateGain = gateGain;
      this.alphaPhaseL = alphaPhaseL; this.alphaPhaseR = alphaPhaseR;
      this.brownState = brownState;

      return true;
    }

    isUnknownMode(mode) {
      switch (mode) {
        case 'sleep': case 'cinema': case 'denoise': case 'valley': case 'surround':
        case 'vocal': case 'fast_pace': case 'restore': case 'live': case 'loudness':
        case 'pure_vocal': case 'bass': case 'suspense': case 'lyrical': case 'alpha_wave':
        case 'gallery': case 'cafe': case 'library': case 'vinyl': case 'tape':
          return false;
        default:
          return true;
      }
    }
  }

  registerProcessor('yueting-hisound', HiSoundProcessor);
})();
