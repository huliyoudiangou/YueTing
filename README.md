<div align="center">
  <br/>
  <img width="116" height="116" src="assets/branding/yueting.png" alt="YueTing Logo">
  <h1>YueTing（悦听）</h1>
  <p><strong>纯净、现代的喜马拉雅第三方客户端（Android 与 Windows 桌面双端）</strong></p>
  <p>Android 基于 Kotlin · Jetpack Compose · Material 3 · AndroidX Media3 ｜ Windows 基于 Tauri 2 · Rust · WebView2</p>

  <p>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/License-AGPL--3.0--or--later-3B7A5E?style=for-the-badge&labelColor=0F2B1F" alt="License">
    </a>
    <img src="https://img.shields.io/badge/Android-7.0%2B-1A4D38?style=for-the-badge&logo=android&logoColor=white" alt="Android 7.0+">
    <img src="https://img.shields.io/badge/ABI-arm64--v8a-2E6F56?style=for-the-badge" alt="arm64-v8a">
  </p>

  <p>
    <a href="#核心特性">核心特性</a> &nbsp;·&nbsp;
    <a href="#安装与升级">安装与升级</a> &nbsp;·&nbsp;
    <a href="#本地构建">本地构建</a> &nbsp;·&nbsp;
    <a href="#许可与致谢">许可与致谢</a>
  </p>
  <br/>
</div>

---

## 核心特性

<table width="100%">
  <tr>
    <td width="50%" valign="top">
      <h3>🧭 发现与浏览</h3>
      <ul>
        <li><b>频道与分类</b>：首页频道可增减、拖拽排序，推荐与小说频道支持分类、子分类筛选及热门/最新排序</li>
        <li><b>官方榜单</b>：独立「榜单」频道，全品类 Top 100 排位徽章与无限滚动</li>
        <li><b>同好专辑</b>：专辑页展示相似专辑，可继续发现同类型内容</li>
      </ul>
    </td>
    <td width="50%" valign="top">
      <h3>🎧 沉浸播放</h3>
      <ul>
        <li><b>后台与系统联动</b>：Media3 托管播放，通知栏与锁屏支持上/下一集控制</li>
        <li><b>20 档实时 DSP 音效</b>：软件音效引擎，预设切换与强度实时调节</li>
        <li><b>智能跳过头尾</b>：接入官方推荐定位，手动模式支持 0–180 秒精确调节</li>
        <li><b>可定制的快捷操作</b>：播放器底部最多固定 4 个常用操作，其余收进「更多」</li>
      </ul>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>💬 互动与选集</h3>
      <ul>
        <li><b>封面弹幕与评论</b>：播放页单集弹幕，评论面板可切换「本集 / 全书」与「热门 / 最新」</li>
        <li><b>百集分段选集</b>：长篇专辑按每 100 集分段展示，待播队列支持区间筛选</li>
        <li><b>灵活播控</b>：0.5×–3.0× 倍速记忆、定时关闭与多档音质切换</li>
        <li><b>文稿阅读</b>：播放页可打开当前单集文稿</li>
      </ul>
    </td>
    <td width="50%" valign="top">
      <h3>📥 离线与书单</h3>
      <ul>
        <li><b>按专辑分组下载</b>：下载队列支持批量暂停、继续与清理，可自动下载已订阅专辑的新集</li>
        <li><b>媒体处理</b>：下载完成后可转为 MP3，自选码率并写入标签、嵌入封面</li>
        <li><b>四维独立书单</b>：听更新、订阅、历史、收藏独立维护，支持书签与备注</li>
        <li><b>边听边缓存</b>：播放过的音频本地缓存，可随时清理</li>
      </ul>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>👤 账号与听时</h3>
      <ul>
        <li><b>多账号切换</b>：Cookie 导入、短信登录，多账号免重登切换</li>
        <li><b>设备听时管理</b>：展示当前设备听时余额，支持福利任务与低余额自动领取</li>
        <li><b>历史同步</b>：收听进度先落盘再上传，失败自动退避重试；可单独关闭云端上传</li>
      </ul>
    </td>
    <td width="50%" valign="top">
      <h3>✨ 质感与偏好</h3>
      <ul>
        <li><b>四个主页面</b>：发现、听过、下载、设置</li>
        <li><b>丰富主题</b>：Android 12+ 动态取色、7 套内置主题、深色与 OLED 纯黑</li>
        <li><b>文字大小</b>：在系统字号基础上继续缩放，保留系统无障碍设置</li>
        <li><b>备份与恢复</b>：订阅、书签、设置与账号可整体导出导入</li>
      </ul>
    </td>
  </tr>
</table>

---

### 💻 Windows 桌面端特性

- **双端互听**：与手机端通过喜马云端历史自动同步收听进度，手机听完换电脑接着播，无需手动备份导入
- **桌面双栏布局**：左侧导航栏、顶部全局搜索、底部全宽播放条与左右双栏宽屏播放器
- **整本专辑播放队列**：从历史、收藏或搜索点播一集时自动扩展为该专辑完整剧集队列
- **离线与备份**：支持转 MP3、写入 ID3 标签与封面，兼容导入手机端导出的备份文件
- **数据安全**：登录凭据使用 Windows DPAPI 本机加密保存，不上传任何第三方服务器

---

## 安装与升级

直接从 [GitHub Releases](https://github.com/huliyoudiangou/YueTing/releases/latest) 下载对应平台的最新版本：

| 平台 | 下载文件 | 安装说明 |
| :--- | :--- | :--- |
| **Android（arm64）** | `YueTing-0.3.26-android.apk` | Android 7.0+ 直接安装；后续版本可在 App 内「设置 → 关于 → 检查更新」一键升级 |
| **Windows 安装版** | `YueTing_0.1.0_x64-setup.exe` | 双击按向导安装（仅当前用户安装，无需管理员权限） |
| **Windows 绿色版** | `YueTing_0.1.0_x64-portable.exe` | 单文件免安装，双击直接运行 |

每个 Release 均附带 `SHA256SUMS` 校验文件，可下载核对文件完整性。

> [!NOTE]
> - **Android 包名与签名**：包名为 `com.makizhang.yueting`，正式 Release 均使用同一项目签名，后续版本可直接覆盖升级并保留数据。如果你使用自己的签名密钥自行编译，签名不同需先备份后卸载旧版再安装。
> - **Windows 首次运行**：首次打开需在「设置 → 账号」中导入 Cookie、使用短信登录，或导入手机端备份；Windows 与手机端账号登录状态不会自动同步凭据本身，首次各登录一次即可。

---

## 本地构建

<details>
<summary><strong>点击展开开发环境、签名配置与源码结构说明</strong></summary>

<br/>

### 构建环境

| 项目 | 要求 |
| :--- | :--- |
| **JDK** | JDK 17（需配置 `JAVA_HOME`） |
| **Android SDK** | `compileSdk 35` / Build-Tools 35 |
| **Gradle** | 使用仓库自带 `android/gradlew`（Gradle 8.9 / AGP 8.7.3） |

### 签名配置

构建 APK 时需提供签名信息（四项缺一不可，可通过环境变量或已被忽略入库的 `android/keystore.properties` 配置）：

```properties
ANDROID_KEYSTORE_PATH=/path/to/release.jks
ANDROID_KEYSTORE_PASSWORD=...
ANDROID_KEY_ALIAS=...
ANDROID_KEY_PASSWORD=...
```

### 常用命令

```sh
# 运行单元测试（无需签名）
./android/gradlew -p android :app:testDebugUnitTest

# 构建 Debug / Release APK
./android/gradlew -p android :app:assembleDebug
./android/gradlew -p android :app:assembleRelease
```

产物输出路径：
- `android/app/build/outputs/apk/debug/app-debug.apk`
- `android/app/build/outputs/apk/release/app-release.apk`

### 源码结构

```text
android/app/src/main/kotlin/com/makizhang/yueting/
├── api/       # 接口封装、签名与数据解析
├── data/      # 本地持久化、多账号、听时账本与历史队列
├── download/  # 离线下载调度、转码与标签写入
├── model/     # 领域数据模型
├── player/    # 播放控制与 DSP 音效处理
├── ui/        # Jetpack Compose 页面与 ViewModel
└── updater/   # 应用内更新检查、下载与校验
```

</details>

---

## 许可与致谢

本项目基于 [AGPL-3.0-or-later](LICENSE) 协议开源，第三方组件与上游来源声明见 [NOTICE](NOTICE)。

在设计与实现过程中，本项目参考和借鉴了以下优秀开源项目：

| 项目 | 链接 | 借鉴内容 | 协议 |
| :--- | :--- | :--- | :--- |
| **XMPlus** | [teikengstudio/XMPlus](https://github.com/teikengstudio/XMPlus) | 协议客户端行为与错误码处理、播放队列按专辑定位与扩展、下载与听时管线设计、历史同步队列防重放与退避策略；Windows 桌面端整体布局骨架参考 | AGPL-3.0-or-later |
| **XIAOYA Nano** | XMPlus 上游组件来源（见 [NOTICE](NOTICE)） | 喜马拉雅极速版登录与活动组件复用来源（经 XMPlus 导出适配） | AGPL-3.0-or-later |
| **Ximalaya-Downloader-Next** | [sld272/Ximalaya-Downloader-Next](https://github.com/sld272/Ximalaya-Downloader-Next) | 协议加密与签名算法、短信/极验登录算法参考（如 `XmlyCrypto` 中的 `xmly/client.py` 来源） | AGPL-3.0-or-later |
| **PiliPlus** | [bggRGjQaUbCoE/PiliPlus](https://github.com/bggRGjQaUbCoE/PiliPlus) | 整体界面设计美学：Material 3 圆角卡片分组、底部导航与顶栏交互风格、列表与宽屏布局设计语言 | GPL-3.0 |

此外：
- 音频解码与 MP3 编码使用 [Symphonia](https://github.com/pdeljanov/Symphonia)（MPL-2.0）与 [LAME (mp3lame)](https://lame.sourceforge.io/)（LGPL）。
- 感谢 [LINUX DO](https://linux.do/) 社区提供的技术交流环境。

> [!IMPORTANT]
> **免责声明**：本项目与喜马拉雅官方无任何关联，仅供个人学习与研究使用，请使用自有账号并遵守相关服务条款。
