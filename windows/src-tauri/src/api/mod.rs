//! Ximalaya API layer for the Windows port, ported from the Android Kotlin client.

pub mod client;
pub mod crypto;
pub mod experience;
pub mod history;
pub mod http;
pub mod login;
pub mod rewards;

pub use client::{
    album_from_api, origin_headers, track_from_api, XmlyClient, ANONYMOUS,
    ANONYMOUS_MAIN_APP_COOKIE, CACHED_ALBUM, COLLECTOR, MAIN_APP_UA, MAX_COMMENT_PAGE_SIZE, MOBILE,
    PAID, PAID_HINT, PARALLEL_PAGE_FETCH, QUALITIES, WEB, WELFARE, XMLY_ALBUM_PAGE_SIZE,
};
pub use crypto::{activity_signature, decrypt, encrypt, fresh_ticket, paid_media_url};
pub use history::history_signature;
pub use http::{
    local_now_ms, server_now_ms, server_now_secs, ServerClock, XmlyHttp, MAX_RESPONSE_BYTES,
    SEARCH_ORIGIN,
};
pub use login::{
    encrypt_mobile, signature as passport_signature, LoginResult, XmlyLogin, CAPTCHA_ID, FIELDS,
    PASSPORT,
};
pub use rewards::{RewardTier, LOW_WATER, TARGET};
