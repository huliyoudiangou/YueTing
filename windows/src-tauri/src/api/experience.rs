//! Home, category, ranking, subscription, favourite, profile, and social surfaces
//! ported from `XmlyExperience.kt`.

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet, VecDeque};

use super::client::{
    json_i64, json_text, nonneg_int, paging_check, query_map, track_from_api, XmlyClient, MOBILE,
    WEB, WELFARE,
};
use super::http::local_now_ms;
use crate::error::AppError;
use crate::model::{cover_url_from, xmly_identifier, Album, Track};

const MAX_TIME_MS: i64 = 2_115_354_119_000;

fn invalid_home() -> AppError {
    AppError::new("invalid_home", "首页数据无效", true)
}

fn cdn_url(raw: Option<&str>) -> Option<String> {
    let value = raw.unwrap_or("").trim();
    if value.is_empty() || value.len() > 16384 || value.chars().any(|c| (c as u32) <= 0x20) {
        return None;
    }
    if let Some(rest) = value.strip_prefix("//") {
        Some(format!("https://{}", rest))
    } else if let Some(rest) = value.strip_prefix("http://") {
        Some(format!("https://{}", rest))
    } else if value.starts_with("https://") {
        Some(value.to_string())
    } else {
        Some(format!(
            "https://imagev2.xmcdn.com/{}",
            value.trim_start_matches('/')
        ))
    }
}

fn rows<'a>(v: Option<&'a Value>) -> Result<Vec<&'a Value>, AppError> {
    let arr: &Vec<Value> = match v {
        Some(Value::Array(a)) => a,
        Some(Value::Object(o)) => match o.get("list").and_then(|x| x.as_array()) {
            Some(a) => a,
            None => return Ok(Vec::new()),
        },
        _ => return Ok(Vec::new()),
    };
    if arr.len() > 500 {
        return Err(invalid_home());
    }
    Ok(arr.iter().filter(|x| x.is_object()).collect())
}

fn text_of(v: Option<&Value>) -> String {
    json_text(v)
}

fn time_val(v: Option<&Value>) -> Result<i64, AppError> {
    let n = json_i64(v).ok_or_else(invalid_home)?;
    if !(0..=MAX_TIME_MS).contains(&n) {
        return Err(invalid_home());
    }
    Ok(n)
}

fn long_opt(v: Option<&Value>) -> Option<i64> {
    json_i64(v).filter(|n| (0..=MAX_TIME_MS).contains(n))
}

fn exp_album(row: &Value) -> Result<Album, AppError> {
    let album_id = text_of(row.get("albumId"));
    if album_id.is_empty() {
        return Err(invalid_home());
    }
    let id = xmly_identifier(&album_id)?;
    let mut map = Map::new();
    map.insert(
        "albumTitle".to_string(),
        json!(text_of(row.get("albumTitle"))),
    );
    map.insert(
        "albumIntro".to_string(),
        json!(text_of(row.get("albumIntro"))),
    );
    map.insert("nickname".to_string(), json!(text_of(row.get("nickname"))));
    for k in ["coverLarge", "coverMiddle", "coverSmall"] {
        map.insert(k.to_string(), json!(text_of(row.get(k))));
    }
    let cover = cover_url_from(&Value::Object(map.clone()));
    let intro = text_of(map.get("albumIntro"));
    Ok(Album {
        id,
        title: text_of(map.get("albumTitle")),
        artist: text_of(map.get("nickname")),
        intro,
        cover_url: cover,
        total: nonneg_int(row.get("trackCount")).unwrap_or(0),
        raw: Value::Object(map),
    })
}

fn subscription_album(row: &Value) -> Result<Album, AppError> {
    let album_id = text_of(row.get("albumId"));
    if album_id.is_empty() {
        return Err(invalid_home());
    }
    let id = xmly_identifier(&album_id)?;
    let mut map = Map::new();
    map.insert(
        "albumTitle".to_string(),
        json!(text_of(row.get("albumTitle"))),
    );
    map.insert(
        "albumIntro".to_string(),
        json!(text_of(row.get("albumIntro"))),
    );
    map.insert("nickname".to_string(), json!(text_of(row.get("nickname"))));
    for k in ["coverLarge", "coverMiddle", "coverSmall"] {
        map.insert(k.to_string(), json!(text_of(row.get(k))));
    }
    map.insert(
        "cover_url".to_string(),
        json!(text_of(row.get("albumCover"))),
    );
    let cover = cover_url_from(&Value::Object(map.clone()));
    let intro = text_of(map.get("albumIntro"));
    Ok(Album {
        id,
        title: text_of(map.get("albumTitle")),
        artist: text_of(map.get("nickname")),
        intro,
        cover_url: cover,
        total: nonneg_int(row.get("trackCount")).unwrap_or(0),
        raw: Value::Object(map),
    })
}

fn exp_track(row: &Value) -> Result<Track, AppError> {
    let id_raw = {
        let a = text_of(row.get("trackId"));
        if a.is_empty() {
            text_of(row.get("id"))
        } else {
            a
        }
    };
    if id_raw.is_empty() {
        return Err(invalid_home());
    }
    let number = xmly_identifier(&id_raw)?;
    let album_raw = {
        let a = text_of(row.get("albumId"));
        if a.is_empty() {
            text_of(row.get("album_id"))
        } else {
            a
        }
    };
    let album_id = if album_raw.is_empty() {
        String::new()
    } else {
        xmly_identifier(&album_raw)?
    };
    let duration = match row.get("duration") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    let mut map = Map::new();
    map.insert(
        "coverLarge".to_string(),
        json!(text_of(row.get("coverLarge"))),
    );
    map.insert(
        "coverMiddle".to_string(),
        json!(text_of(row.get("coverMiddle"))),
    );
    map.insert(
        "coverSmall".to_string(),
        json!(text_of(row.get("coverSmall"))),
    );
    map.insert("cover_url".to_string(), json!(text_of(row.get("cover"))));
    let is_paid = row
        .get("isPaid")
        .and_then(|v| v.as_bool())
        .or_else(|| row.get("paid").and_then(|v| v.as_bool()));
    let is_authorized = row
        .get("isAuthorized")
        .and_then(|v| v.as_bool())
        .or_else(|| row.get("authorized").and_then(|v| v.as_bool()));
    Ok(Track {
        id: format!("xmly:{}", number),
        number,
        title: text_of(row.get("title")),
        artist: text_of(row.get("nickname")),
        album: text_of(row.get("albumTitle")),
        album_id,
        duration,
        order_no: None,
        episode: None,
        is_paid,
        is_authorized,
        cover_url: cover_url_from(&Value::Object(map)),
        intro: String::new(),
    })
}

fn section(title: &str, rows_list: &[&Value], ranking: bool) -> Result<Value, AppError> {
    let mut albums: Vec<Album> = Vec::new();
    let mut stats = Map::new();
    let mut ids = HashSet::new();
    for row in rows_list {
        let album = exp_album(row)?;
        if !ids.insert(album.id.clone()) {
            continue;
        }
        let score = row
            .get("albumScore")
            .and_then(|v| match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.parse::<f64>().ok(),
                _ => None,
            })
            .filter(|d| d.is_finite() && (0.0..=10.0).contains(d));
        stats.insert(
            album.id.clone(),
            json!({
                "score": score,
                "playCount": long_opt(row.get("playCount")),
                "subscribeCount": nonneg_int(row.get("subscribeCount")),
                "finished": row.get("isFinished") == Some(&Value::Bool(true)),
            }),
        );
        albums.push(album);
    }
    let final_title = if title.is_empty() {
        if ranking {
            "排行榜"
        } else {
            "推荐专辑"
        }
    } else {
        title
    };
    Ok(json!({
        "title": final_title,
        "albums": albums,
        "isRanking": ranking,
        "stats": Value::Object(stats),
    }))
}

fn find_string_bfs(root: &Value, keys: &[&str]) -> Option<String> {
    let mut queue = VecDeque::new();
    queue.push_back(root);
    let mut visited = 0usize;
    while let Some(node) = queue.pop_front() {
        visited += 1;
        if visited >= 3000 {
            break;
        }
        match node {
            Value::Object(map) => {
                for k in keys {
                    if let Some(s) = map
                        .get(*k)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        return Some(s.to_string());
                    }
                }
                for v in map.values() {
                    if v.is_object() || v.is_array() {
                        queue.push_back(v);
                    }
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    if v.is_object() || v.is_array() {
                        queue.push_back(v);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn accepted_ret(v: Option<&Value>) -> bool {
    let n = match v {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    n == Some(200) || n == Some(0)
}

fn extract_uid_from_map(value: &Value) -> Option<String> {
    for key in ["uid", "anchorUid", "albumUid"] {
        if let Some(v) = value.get(key) {
            let digits = match v {
                Value::Number(n) => n.as_i64().filter(|x| *x > 0).map(|x| x.to_string()),
                Value::String(s) => {
                    let t = s.trim();
                    if !t.is_empty() && t != "0" && t.bytes().all(|b| b.is_ascii_digit()) {
                        Some(t.to_string())
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if digits.is_some() {
                return digits;
            }
        }
    }
    None
}

impl XmlyClient {
    fn require_account_exp(&self) -> Result<(), AppError> {
        if self.credentials().is_none() {
            return Err(AppError::new(
                "login_required",
                "登录后使用订阅、收藏和更新",
                true,
            ));
        }
        Ok(())
    }

    fn exp_get(&self, path: &str, query: BTreeMap<String, String>) -> Result<Value, AppError> {
        let payload = if self.credentials().is_some() {
            self.req_get(&self.mobile_origin(), path, &query, true, true, false)?
        } else {
            self.get_mobile(path, &query)?
        };
        payload
            .get("data")
            .filter(|v| v.is_object())
            .cloned()
            .ok_or_else(invalid_home)
    }

    pub fn channels(&self) -> Result<Value, AppError> {
        let data = self.exp_get(
            &format!("/lite-mobile/index/v1/subPages/{}", local_now_ms()),
            query_map(&[
                ("latestTheaterViewTimestamp", "0".to_string()),
                ("theaterDefaultMark", "0".to_string()),
            ]),
        )?;
        let mut seen = HashSet::new();
        let mut list = Vec::new();
        for row in rows(data.get("subPages"))? {
            let id = nonneg_int(row.get("pageId")).ok_or_else(invalid_home)?;
            let title = text_of(row.get("title")).trim().to_string();
            if id <= 0 || title.is_empty() || !seen.insert(id) {
                return Err(invalid_home());
            }
            list.push(json!({ "pageId": id, "title": title }));
        }
        let total = list.len();
        Ok(json!({ "list": list, "total": total }))
    }

    pub fn home(&self, page_id: i32, tab_id: Option<i32>) -> Result<Value, AppError> {
        if page_id <= 0 {
            return Err(AppError::new("invalid_page", "频道无效", true));
        }
        let mut query = query_map(&[("pageId", page_id.to_string())]);
        if let Some(t) = tab_id {
            query.insert("tabId".to_string(), t.to_string());
        }
        let data = self.exp_get(
            &format!("/lite-mobile/index/v1/modules/{}", local_now_ms()),
            query,
        )?;
        let modules = data
            .get("modules")
            .and_then(|m| m.get("list"))
            .ok_or_else(invalid_home)?;
        let mut sections: Vec<Value> = Vec::new();
        let mut tabs: Vec<Value> = Vec::new();
        let mut tab_ids = HashSet::new();
        for module in rows(Some(modules))? {
            match module
                .get("moduleCode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
            {
                "pageTab" => {
                    for raw_tab in rows(module.get("list"))? {
                        let id = nonneg_int(raw_tab.get("tabId")).ok_or_else(invalid_home)?;
                        let title = text_of(raw_tab.get("title")).trim().to_string();
                        if id <= 0 || title.is_empty() || !tab_ids.insert(id) {
                            return Err(invalid_home());
                        }
                        tabs.push(json!({ "tabId": id, "title": title }));
                    }
                }
                "rankingLists" => {
                    let mut rankings = rows(module.get("list"))?;
                    rankings.sort_by_key(|r| {
                        std::cmp::Reverse(r.get("isDefault") == Some(&Value::Bool(true)))
                    });
                    for ranking in rankings {
                        let inner = rows(ranking.get("list"))?;
                        if !inner.is_empty() {
                            sections.push(section(
                                &text_of(ranking.get("rankingListName")),
                                &inner,
                                true,
                            )?);
                        }
                    }
                }
                "feedStream" => {
                    let mut albums = Vec::new();
                    for item in rows(module.get("list"))? {
                        if item.get("itemType") != Some(&Value::String("ALBUM".to_string())) {
                            continue;
                        }
                        let obj = item
                            .get("item")
                            .filter(|v| v.is_object())
                            .ok_or_else(invalid_home)?;
                        albums.push(obj);
                    }
                    if !albums.is_empty() {
                        sections.push(section(&text_of(module.get("title")), &albums, false)?);
                    }
                }
                "contentPool" => {
                    let inner = rows(module.get("list"))?;
                    if !inner.is_empty() {
                        sections.push(section(&text_of(module.get("title")), &inner, false)?);
                    }
                }
                _ => {}
            }
        }
        Ok(json!({ "sections": sections, "tabs": tabs }))
    }

    pub fn home_default(&self, page_id: i32) -> Result<Value, AppError> {
        self.home(page_id, None)
    }

    pub fn categories(&self) -> Result<Value, AppError> {
        let payload = self.req_get(
            &self.search_origin(),
            "/revision/category/allCategoryInfo",
            &BTreeMap::new(),
            false,
            true,
            false,
        )?;
        let mut groups = Vec::new();
        let mut seen_groups = HashSet::new();
        for raw_group in rows(payload.get("data"))? {
            let Some(gid) = nonneg_int(raw_group.get("id")) else {
                continue;
            };
            let gname = text_of(raw_group.get("name")).trim().to_string();
            if gid <= 0 || gname.is_empty() || !seen_groups.insert(gid) {
                continue;
            }
            let mut cats = Vec::new();
            let mut seen_cats = HashSet::new();
            for raw_cat in rows(raw_group.get("categories"))? {
                let Some(cid) = nonneg_int(raw_cat.get("id")) else {
                    continue;
                };
                let mut cname = text_of(raw_cat.get("displayName")).trim().to_string();
                if cname.is_empty() {
                    cname = text_of(raw_cat.get("name")).trim().to_string();
                }
                if cid <= 0 || cname.is_empty() || !seen_cats.insert(cid) {
                    continue;
                }
                let mut subs = Vec::new();
                let mut seen_sub_names = HashSet::new();
                for raw_sub in rows(raw_cat.get("subcategories"))? {
                    let Some(sid) = nonneg_int(raw_sub.get("id")) else {
                        continue;
                    };
                    let mut sname = text_of(raw_sub.get("displayValue")).trim().to_string();
                    if sname.is_empty() {
                        sname = text_of(raw_sub.get("name")).trim().to_string();
                    }
                    if sid <= 0 || sname.is_empty() || !seen_sub_names.insert(sname.clone()) {
                        continue;
                    }
                    subs.push(json!({ "id": sid, "name": sname }));
                }
                cats.push(json!({ "id": cid, "name": cname, "subcategories": subs }));
            }
            if !cats.is_empty() {
                groups.push(json!({ "id": gid, "name": gname, "categories": cats }));
            }
        }
        let total = groups.len();
        Ok(json!({ "list": groups, "total": total }))
    }

    pub fn category_albums(
        &self,
        category_id: i32,
        subcategory: Option<&str>,
        sort: i32,
        page: i32,
        page_size: i32,
    ) -> Result<Value, AppError> {
        if category_id <= 0 {
            return Err(AppError::new("invalid_category", "分类无效", true));
        }
        paging_check(page, page_size, 50)?;
        let mut query = query_map(&[
            ("pageNum", page.to_string()),
            ("pageSize", page_size.to_string()),
            ("sort", sort.to_string()),
            ("categoryId", category_id.to_string()),
        ]);
        if let Some(sub) = subcategory.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            query.insert("metadataValues".to_string(), sub.to_string());
        }
        let payload = self.req_get(
            &self.search_origin(),
            "/revision/category/v2/albums",
            &query,
            false,
            true,
            false,
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(invalid_home)?;
        let total = nonneg_int(data.get("total")).unwrap_or(0);
        let mut albums = Vec::new();
        let mut stats = Map::new();
        let mut seen = HashSet::new();
        for row in rows(data.get("albums"))? {
            let raw_id = text_of(row.get("albumId"));
            if raw_id.is_empty() {
                continue;
            }
            let Ok(id) = xmly_identifier(&raw_id) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let title = text_of(row.get("albumTitle")).trim().to_string();
            if title.is_empty() {
                continue;
            }
            let artist = text_of(row.get("albumUserNickName")).trim().to_string();
            let intro = text_of(row.get("intro")).trim().to_string();
            let cover_raw = text_of(row.get("albumCoverPath"));
            let cover = cdn_url(Some(&cover_raw));
            let track_count = nonneg_int(row.get("albumTrackCount")).unwrap_or(0);
            let mut plain = Map::new();
            plain.insert("albumTitle".to_string(), json!(title));
            plain.insert("albumIntro".to_string(), json!(intro));
            plain.insert("nickname".to_string(), json!(artist));
            plain.insert("cover_url".to_string(), json!(cover));
            stats.insert(id.clone(), json!({
                "score": Value::Null,
                "playCount": long_opt(row.get("albumPlayCount")),
                "subscribeCount": Value::Null,
                "finished": row.get("isFinished") == Some(&Value::Bool(true)) || nonneg_int(row.get("isFinished")) == Some(2),
            }));
            albums.push(Album {
                id: id.clone(),
                title,
                artist,
                intro,
                cover_url: cover,
                total: track_count,
                raw: Value::Object(plain),
            });
        }
        let has_more = !albums.is_empty() && (total <= 0 || page * page_size < total) && page < 150;
        Ok(
            json!({ "albums": albums, "stats": Value::Object(stats), "total": total, "hasMore": has_more }),
        )
    }

    pub fn category_albums_default(&self, category_id: i32, page: i32) -> Result<Value, AppError> {
        self.category_albums(category_id, None, 1, page, 20)
    }

    pub fn ranking_lists(&self) -> Result<Value, AppError> {
        let q = query_map(&[
            ("channel", "and-a1".to_string()),
            ("device", "android".to_string()),
            ("includeActivity", "true".to_string()),
            ("includeSpecial", "true".to_string()),
            ("scale", "2".to_string()),
            ("version", "9.4.32".to_string()),
        ]);
        let payload = self.req_get(
            MOBILE,
            "/mobile/discovery/v2/rankingList/group",
            &q,
            false,
            true,
            false,
        )?;
        let mut list = Vec::new();
        let mut seen = HashSet::new();
        for group in rows(payload.get("datas"))? {
            for item in rows(group.get("list"))? {
                if item.get("contentType") != Some(&Value::String("album".to_string())) {
                    continue;
                }
                let Some(id) = nonneg_int(item.get("rankingListId")) else {
                    continue;
                };
                let key = text_of(item.get("key")).trim().to_string();
                let title = text_of(item.get("title")).trim().to_string();
                if id <= 0 || key.is_empty() || title.is_empty() || !seen.insert(key.clone()) {
                    continue;
                }
                let cover_raw = text_of(item.get("coverPath"));
                list.push(json!({
                    "id": id,
                    "key": key,
                    "title": title,
                    "subtitle": text_of(item.get("subtitle")).trim(),
                    "coverUrl": cdn_url(Some(&cover_raw)),
                }));
            }
        }
        let total = list.len();
        Ok(json!({ "list": list, "total": total }))
    }

    pub fn ranking_albums(
        &self,
        ranking_id: i32,
        key: &str,
        page: i32,
        page_size: i32,
    ) -> Result<Value, AppError> {
        paging_check(page, page_size, 50)?;
        let q = query_map(&[
            ("device", "android".to_string()),
            ("key", key.to_string()),
            ("pageId", page.to_string()),
            ("pageSize", page_size.to_string()),
            ("rankingListId", ranking_id.to_string()),
            ("version", "9.4.32".to_string()),
            ("target", "main".to_string()),
        ]);
        let payload = self.req_get(
            MOBILE,
            "/mobile/discovery/v3/rankingList/album",
            &q,
            false,
            true,
            false,
        )?;
        let total = nonneg_int(payload.get("totalCount")).unwrap_or(0);
        let max_page = nonneg_int(payload.get("maxPageId")).unwrap_or(0);
        let mut albums = Vec::new();
        let mut stats = Map::new();
        let mut seen = HashSet::new();
        for row in rows(payload.get("list"))? {
            let raw_id = {
                let a = text_of(row.get("albumId"));
                if a.is_empty() {
                    text_of(row.get("id"))
                } else {
                    a
                }
            };
            if raw_id.is_empty() {
                continue;
            }
            let Ok(id) = xmly_identifier(&raw_id) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let title = text_of(row.get("title")).trim().to_string();
            if title.is_empty() {
                continue;
            }
            let artist = text_of(row.get("nickname")).trim().to_string();
            let intro = text_of(row.get("intro")).trim().to_string();
            let cover_raw = [
                row.get("coverMiddle"),
                row.get("albumCoverUrl290"),
                row.get("coverSmall"),
            ]
            .into_iter()
            .map(text_of)
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            let cover = cdn_url(Some(&cover_raw));
            let track_count = nonneg_int(row.get("tracksCounts"))
                .or_else(|| nonneg_int(row.get("tracks")))
                .unwrap_or(0);
            let mut plain = Map::new();
            plain.insert("albumTitle".to_string(), json!(title));
            plain.insert("albumIntro".to_string(), json!(intro));
            plain.insert("nickname".to_string(), json!(artist));
            plain.insert("cover_url".to_string(), json!(cover));
            if let Some(uid) = long_opt(row.get("uid")) {
                if uid > 0 {
                    plain.insert("uid".to_string(), json!(uid));
                }
            }
            let score = row
                .get("score")
                .and_then(|v| match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(s) => s.parse::<f64>().ok(),
                    _ => None,
                })
                .filter(|d| *d > 0.0);
            stats.insert(id.clone(), json!({
                "score": score,
                "playCount": long_opt(row.get("playsCounts")),
                "subscribeCount": Value::Null,
                "finished": nonneg_int(row.get("isFinished")) == Some(2) || nonneg_int(row.get("serialState")) == Some(2),
            }));
            albums.push(Album {
                id: id.clone(),
                title,
                artist,
                intro,
                cover_url: cover,
                total: track_count,
                raw: Value::Object(plain),
            });
        }
        let has_more = !albums.is_empty()
            && if max_page > 0 {
                page < max_page
            } else if total > 0 {
                page * page_size < total
            } else {
                albums.len() as i32 >= page_size
            };
        let final_total = total.max(albums.len() as i32);
        Ok(
            json!({ "albums": albums, "stats": Value::Object(stats), "total": final_total, "hasMore": has_more }),
        )
    }

    pub fn ranking_albums_default(&self, ranking_id: i32, key: &str) -> Result<Value, AppError> {
        self.ranking_albums(ranking_id, key, 1, 20)
    }

    pub fn album_similar(&self, album_id: &str) -> Result<Vec<Album>, AppError> {
        let number = xmly_identifier(album_id)?;
        let q = query_map(&[("albumId", number.clone())]);
        let payload = self.req_get(
            &self.mobile_origin(),
            &format!(
                "/album-mobile/album/similar/querySimilarAlbumList/ts-{}",
                local_now_ms()
            ),
            &q,
            true,
            true,
            false,
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(|| AppError::new("invalid_similar", "相关推荐无效", true))?;
        let mut seen = HashSet::from([number]);
        let mut out: Vec<Album> = Vec::new();
        let mut collect = |v: Option<&Value>| -> Result<(), AppError> {
            for row in rows(v)? {
                if row.get("adInfo").is_some() {
                    continue;
                }
                if let Ok(album) = exp_album(row) {
                    if seen.insert(album.id.clone()) {
                        out.push(album);
                    }
                }
            }
            Ok(())
        };
        collect(data.get("anchorOtherAlbums").and_then(|o| o.get("albums")))?;
        if let Some(recommended) = data.get("recommendAlbumResult").filter(|v| v.is_object()) {
            if nonneg_int(recommended.get("ret")) != Some(0) {
                let msg = text_of(recommended.get("msg"));
                return Err(AppError::new(
                    "similar_failed",
                    if msg.is_empty() {
                        "相关推荐暂时无法加载，请重试".to_string()
                    } else {
                        msg
                    },
                    false,
                ));
            }
            collect(recommended.get("albums"))?;
        }
        Ok(out)
    }

    pub fn subscriptions(&self, page: i32, page_size: i32) -> Result<Value, AppError> {
        self.require_account_exp()?;
        paging_check(page, page_size, 50)?;
        let data = self.exp_get(
            &format!(
                "/fsubscribe-web/subscribe/comprehensive/rank/{}",
                local_now_ms()
            ),
            query_map(&[
                ("pageId", page.to_string()),
                ("sign", "2".to_string()),
                ("size", page_size.to_string()),
            ]),
        )?;
        let mut seen = HashSet::new();
        let mut items: Vec<Value> = Vec::new();
        for row in rows(data.get("albumResults"))?
            .into_iter()
            .take(page_size as usize)
        {
            if text_of(row.get("albumId")).is_empty() {
                continue;
            }
            let album = subscription_album(row)?;
            if !seen.insert(album.id.clone()) {
                continue;
            }
            let updated_at = match row.get("lastUpdateAt") {
                Some(v) => time_val(Some(v))?,
                None => 0,
            };
            items.push(json!({
                "album": album,
                "latestTitle": text_of(row.get("trackTitle")),
                "unreadCount": nonneg_int(row.get("unreadNum")).unwrap_or(0),
                "updatedAt": updated_at,
            }));
        }
        let raw_more = data
            .get("hasMore")
            .and_then(|v| v.as_bool())
            .unwrap_or(items.len() as i32 >= page_size);
        let has_more = raw_more && !items.is_empty();
        Ok(json!({ "items": items, "hasMore": has_more }))
    }

    pub fn subscriptions_default(&self, page: i32) -> Result<Value, AppError> {
        self.subscriptions(page, 30)
    }

    pub fn favorites(&self, page: i32, page_size: i32) -> Result<Value, AppError> {
        self.require_account_exp()?;
        paging_check(page, page_size, 50)?;
        let data = self.exp_get(
            "/lite-mobile/like/v1/user-likes",
            query_map(&[
                ("pageId", page.to_string()),
                ("pageSize", page_size.to_string()),
            ]),
        )?;
        let max_page = nonneg_int(data.get("maxPageId")).unwrap_or(0);
        let mut seen = HashSet::new();
        let mut items: Vec<Track> = Vec::new();
        for row in rows(data.get("dataList"))?
            .into_iter()
            .take(page_size as usize)
        {
            if nonneg_int(row.get("resourceType")) != Some(1) {
                continue;
            }
            let tid = {
                let a = text_of(row.get("trackId"));
                if a.is_empty() {
                    text_of(row.get("id"))
                } else {
                    a
                }
            };
            if tid.is_empty() {
                continue;
            }
            let track = exp_track(row)?;
            if track.album_id.is_empty() {
                continue;
            }
            if !seen.insert(track.id.clone()) {
                return Err(AppError::new(
                    "repeated_page",
                    "收藏列表重复，请刷新后重试",
                    false,
                ));
            }
            items.push(track);
        }
        let has_more = max_page > 0 && page < max_page && !items.is_empty();
        Ok(json!({ "items": items, "hasMore": has_more }))
    }

    pub fn favorites_default(&self, page: i32) -> Result<Value, AppError> {
        self.favorites(page, 30)
    }

    pub fn updates(&self, before: Option<i64>, page_size: i32) -> Result<Value, AppError> {
        self.require_account_exp()?;
        paging_check(1, page_size, 50)?;
        if let Some(b) = before {
            if b <= 0 || b > MAX_TIME_MS {
                return Err(invalid_home());
            }
        }
        let mut query = query_map(&[("sign", "2".to_string()), ("size", page_size.to_string())]);
        if let Some(b) = before {
            query.insert("timeline".to_string(), b.to_string());
        }
        let data = self.exp_get(
            &format!("/track-feed/v1/track-feed/dynamic/ts-{}", local_now_ms()),
            query,
        )?;
        let mut seen = HashSet::new();
        let mut cursor: Option<i64> = None;
        let mut items: Vec<Value> = Vec::new();
        for row in rows(data.get("trackResults"))?
            .into_iter()
            .take(page_size as usize)
        {
            let tid = {
                let a = text_of(row.get("trackId"));
                if a.is_empty() {
                    text_of(row.get("id"))
                } else {
                    a
                }
            };
            if tid.is_empty() {
                continue;
            }
            let Some(timeline) = long_opt(row.get("timeline")) else {
                continue;
            };
            let track = exp_track(row)?;
            if !seen.insert(track.id.clone()) {
                return Err(AppError::new(
                    "repeated_page",
                    "更新列表重复，请刷新后重试",
                    false,
                ));
            }
            cursor = Some(timeline);
            let published = long_opt(row.get("createdAt")).unwrap_or(timeline);
            items.push(json!({ "track": track, "publishedAt": published }));
        }
        let has_more = data
            .get("hasMore")
            .and_then(|v| v.as_bool())
            .ok_or_else(invalid_home)?;
        let next = cursor;
        if let (Some(b), Some(n)) = (before, next) {
            if n >= b {
                return Err(AppError::new(
                    "repeated_page",
                    "暂时无法读取更早的更新，已保留当前列表",
                    false,
                ));
            }
        }
        let out_more = has_more && next.map(|n| n > 0).unwrap_or(false);
        Ok(json!({ "items": items, "hasMore": out_more, "nextTimeline": next }))
    }

    pub fn updates_default(&self) -> Result<Value, AppError> {
        self.updates(None, 30)
    }

    pub fn set_subscribed(
        &self,
        album_id: &str,
        subscribed: bool,
        anchor_uid: Option<&str>,
    ) -> Result<(), AppError> {
        self.require_account_exp()?;
        let id = xmly_identifier(album_id)?;
        let my_uid = self
            .context()?
            .get("uid")
            .filter(|s| !s.is_empty())
            .cloned();
        let resolved_anchor = if subscribed {
            match anchor_uid
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            {
                Some(s) => Some(s.to_string()),
                None => self.resolve_album_anchor_uid(&id),
            }
        } else {
            None
        };
        let mut was_following: Option<bool> = None;
        if subscribed {
            if let (Some(anchor), Some(my)) = (&resolved_anchor, &my_uid) {
                if anchor != my {
                    if let Ok(list) = self.following(my) {
                        was_following = Some(list.iter().any(|u| {
                            u.get("uid").and_then(|v| v.as_str()) == Some(anchor.as_str())
                        }));
                    }
                }
            }
        }
        let path = if subscribed {
            "/revision/subscription/setSubscriptionAlbum"
        } else {
            "/revision/subscription/cancelSubscriptionAlbum"
        };
        let form = query_map(&[("albumId", id)]);
        let payload = self.req_post_form(&self.web_origin(), path, &form, false, false)?;
        if !accepted_ret(payload.get("ret")) {
            return Err(invalid_home());
        }
        if subscribed && was_following == Some(false) {
            if let Some(anchor) = resolved_anchor {
                let _ = self.cancel_follow(&anchor);
            }
        }
        Ok(())
    }

    pub fn set_subscribed_default(&self, album_id: &str, subscribed: bool) -> Result<(), AppError> {
        self.set_subscribed(album_id, subscribed, None)
    }

    fn web_origin(&self) -> String {
        WEB.to_string()
    }

    fn resolve_album_anchor_uid(&self, album_id: &str) -> Option<String> {
        let page = self.album(album_id, 1, 1, true).ok()?;
        extract_uid_from_map(&page.album.raw)
    }

    pub fn cancel_follow(&self, following_uid: &str) -> Result<(), AppError> {
        self.require_account_exp()?;
        let uid = xmly_identifier(following_uid)?;
        let form = query_map(&[("followingUid", uid)]);
        let payload = self.req_post_form(
            &self.web_origin(),
            "/revision/follow/cancelFollow",
            &form,
            false,
            false,
        )?;
        if !accepted_ret(payload.get("ret")) {
            return Err(invalid_home());
        }
        Ok(())
    }

    pub fn set_following(&self, following_uid: &str, following: bool) -> Result<(), AppError> {
        self.require_account_exp()?;
        let uid = xmly_identifier(following_uid)?;
        if self.uid().as_deref() == Some(uid.as_str()) {
            return Err(AppError::new("invalid_anchor", "不能关注自己", true));
        }
        let form = query_map(&[
            ("isFollow", following.to_string()),
            ("subBizType", "1".to_string()),
            ("toUid", uid),
            ("bizType", "11".to_string()),
        ]);
        self.req_post_form(&self.mobile_origin(), "/fans/follow", &form, false, true)?;
        Ok(())
    }

    pub fn set_favorite(&self, track: &Track, favorite: bool) -> Result<(), AppError> {
        self.set_favorite_by_id(&track.id, &track.album_id, favorite)
    }

    pub fn set_favorite_by_id(
        &self,
        track_id: &str,
        album_id: &str,
        favorite: bool,
    ) -> Result<(), AppError> {
        self.require_account_exp()?;
        let id = xmly_identifier(track_id)?;
        let mut album = if album_id.is_empty() {
            String::new()
        } else {
            xmly_identifier(album_id)?
        };
        if album.is_empty() {
            album = self.track(&id)?.album_id;
        }
        if album.is_empty() {
            return Err(AppError::new("missing_album", "缺少专辑标识", true));
        }
        let path = if favorite {
            "/lite-mobile/like/v1/like"
        } else {
            "/lite-mobile/like/v1/dislike"
        };
        let form = query_map(&[
            ("resourceId", id),
            ("albumId", album),
            ("resourceType", "1".to_string()),
        ]);
        let payload = self.req_post_form(&self.mobile_origin(), path, &form, false, false)?;
        if nonneg_int(payload.get("ret")) != Some(0) {
            return Err(invalid_home());
        }
        Ok(())
    }

    pub fn set_liked(&self, track_id: &str, liked: bool) -> Result<(), AppError> {
        self.require_account_exp()?;
        let id = xmly_identifier(track_id)?;
        let form = query_map(&[
            ("trackId", id),
            ("playTime", "1".to_string()),
            ("favorite", liked.to_string()),
        ]);
        self.req_post_form(
            &self.mobile_origin(),
            "/favourite-business/favorite/track",
            &form,
            false,
            false,
        )?;
        Ok(())
    }

    pub fn track_counts(&self, track_id: &str) -> Result<Value, AppError> {
        self.require_account_exp()?;
        let number = xmly_identifier(track_id)?;
        let q = query_map(&[
            ("device", "android".to_string()),
            ("trackId", number.clone()),
        ]);
        let response = self.req_get(
            &self.mobile_origin(),
            &format!(
                "/fmobile-track/fmobile/track/playpage/{}/ts-{}",
                number,
                local_now_ms()
            ),
            &q,
            true,
            true,
            true,
        )?;
        let info = response
            .get("trackInfo")
            .filter(|v| v.is_object())
            .ok_or_else(invalid_home)?;
        if xmly_identifier(&text_of(info.get("trackId")))? != number {
            return Err(AppError::new("id_mismatch", "返回的声音 ID 不匹配", true));
        }
        let likes = info
            .get("likes")
            .and_then(|v| v.as_i64())
            .filter(|n| *n >= 0);
        let favorites = info
            .get("likeCount")
            .and_then(|v| v.as_i64())
            .filter(|n| *n >= 0);
        Ok(json!({ "likes": likes, "favorites": favorites }))
    }

    pub fn profile(&self) -> Result<Value, AppError> {
        self.require_account_exp()?;
        let uid = self
            .context()?
            .get("uid")
            .cloned()
            .ok_or_else(invalid_home)?;
        let payload = self.profile_payload(&uid)?;
        let counts = self.social_counts(&uid).ok();
        let nickname = find_string_bfs(&payload, &["nickname", "userName", "name", "nickName"])
            .unwrap_or_default();
        let avatar = find_string_bfs(
            &payload,
            &["avatar", "avatarUrl", "logoPic", "smallLogo", "cover"],
        );
        let mobile =
            find_string_bfs(&payload, &["mobile", "phone", "mobilePhone"]).unwrap_or_default();
        if nickname.is_empty() && avatar.is_none() && mobile.is_empty() {
            return Err(AppError::new("profile_unavailable", "账号资料不可用", true));
        }
        Ok(json!({
            "uid": uid,
            "nickname": nickname,
            "avatarUrl": cdn_url(avatar.as_deref()),
            "intro": find_string_bfs(&payload, &["personalSignature", "intro", "description"]).unwrap_or_default(),
            "followers": counts.as_ref().and_then(|c| c.get("followers").cloned()).unwrap_or(Value::Null),
            "following": counts.as_ref().and_then(|c| c.get("following").cloned()).unwrap_or(Value::Null),
            "subscriptions": counts.as_ref().and_then(|c| c.get("subscriptions").cloned()).unwrap_or(Value::Null),
        }))
    }

    pub fn user_page(&self, uid: &str) -> Result<Value, AppError> {
        let q = query_map(&[("uid", uid.to_string())]);
        let payload = self.req_get(
            &self.search_origin(),
            "/revision/user",
            &q,
            true,
            true,
            false,
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(invalid_home)?;
        let mut albums = Vec::new();
        let empty_map = Map::new();
        let pub_info = data
            .get("pubPageInfo")
            .and_then(|v| v.as_object())
            .unwrap_or(&empty_map);
        let mut nickname = String::new();
        let mut avatar: Option<String> = None;
        let mut intro = String::new();
        if let Some(list) = pub_info.get("pubInfoList").and_then(|v| v.as_array()) {
            for item in list {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let id = obj.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                if id <= 0 {
                    continue;
                }
                if nickname.is_empty() {
                    nickname = obj
                        .get("anchorNickName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                }
                let cover_str = obj.get("coverPath").and_then(|v| v.as_str()).unwrap_or("");
                if avatar.is_none() {
                    avatar = cdn_url(Some(cover_str));
                }
                let title = obj.get("title").and_then(|v| v.as_str()).unwrap_or("");
                let sub_title = obj.get("subTitle").and_then(|v| v.as_str()).unwrap_or("");
                let total = obj
                    .get("trackCount")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .max(0);
                let mut raw = Map::new();
                raw.insert("id".to_string(), json!(id));
                raw.insert("albumId".to_string(), json!(id.to_string()));
                raw.insert("title".to_string(), json!(title));
                raw.insert("albumTitle".to_string(), json!(title));
                raw.insert("intro".to_string(), json!(sub_title));
                raw.insert("total".to_string(), json!(total));
                raw.insert(
                    "isFinished".to_string(),
                    json!(obj.get("isFinished") == Some(&Value::Bool(true))),
                );
                raw.insert(
                    "isPaid".to_string(),
                    json!(obj.get("isPaid") == Some(&Value::Bool(true))),
                );
                albums.push(Album {
                    id: id.to_string(),
                    title: title.to_string(),
                    artist: obj
                        .get("anchorNickName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    intro: sub_title.to_string(),
                    cover_url: cdn_url(Some(cover_str)),
                    total: total as i32,
                    raw: Value::Object(raw),
                });
            }
        }
        if nickname.is_empty() || avatar.is_none() || intro.is_empty() {
            if let Ok(self_p) = self.profile_of(uid) {
                if nickname.is_empty() {
                    nickname = self_p
                        .get("nickname")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                }
                if avatar.is_none() {
                    avatar = self_p
                        .get("avatarUrl")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                }
                if intro.is_empty() {
                    intro = self_p
                        .get("intro")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                }
            }
        }
        let fans = data
            .get("fansPageInfo")
            .and_then(|v| v.get("totalCount"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let following = data
            .get("followingPageInfo")
            .and_then(|v| v.get("totalCount"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let total_albums = pub_info
            .get("totalCount")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        Ok(json!({
            "uid": uid,
            "nickname": nickname,
            "avatarUrl": avatar,
            "intro": intro,
            "followers": fans,
            "following": following,
            "albums": albums,
            "totalAlbums": total_albums,
        }))
    }

    fn profile_of(&self, uid: &str) -> Result<Value, AppError> {
        let q = query_map(&[
            ("uid", uid.to_string()),
            ("includeProfile", "1".to_string()),
        ]);
        let payload = self.req_get(
            &self.search_origin(),
            "/revision/user",
            &q,
            true,
            true,
            false,
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(invalid_home)?;
        let avatar = find_string_bfs(data, &["coverPath", "avatar", "cover"]);
        Ok(json!({
            "uid": uid,
            "nickname": find_string_bfs(data, &["anchorNickName", "nickname", "userName"]).unwrap_or_default(),
            "avatarUrl": cdn_url(avatar.as_deref()),
            "intro": find_string_bfs(data, &["description", "intro"]).unwrap_or_default(),
        }))
    }

    fn social_list(
        &self,
        uid: &str,
        page_key: &str,
        list_key: &str,
    ) -> Result<Vec<Value>, AppError> {
        let q = query_map(&[("uid", uid.to_string())]);
        let payload = self.req_get(
            &self.search_origin(),
            "/revision/user",
            &q,
            true,
            true,
            false,
        )?;
        let list = payload
            .get("data")
            .and_then(|d| d.get(page_key))
            .and_then(|p| p.get(list_key))
            .and_then(|v| v.as_array());
        let Some(list) = list else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for item in list {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let id = obj.get("uid").and_then(|v| v.as_i64()).unwrap_or(0);
            if id <= 0 {
                continue;
            }
            let nick_a = obj
                .get("anchorNickName")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let nick_b = obj.get("nickName").and_then(|v| v.as_str()).unwrap_or("");
            out.push(json!({
                "uid": id.to_string(),
                "nickname": if nick_a.is_empty() { nick_b } else { nick_a },
                "avatarUrl": cdn_url(obj.get("coverPath").and_then(|v| v.as_str())),
                "followers": obj.get("followerCount").and_then(|v| v.as_i64()).unwrap_or(0),
                "albums": obj.get("albumCount").and_then(|v| v.as_i64()).unwrap_or(0),
                "intro": obj.get("description").and_then(|v| v.as_str()).unwrap_or(""),
            }));
        }
        Ok(out)
    }

    pub fn following(&self, uid: &str) -> Result<Vec<Value>, AppError> {
        self.social_list(uid, "followingPageInfo", "followInfoList")
    }

    pub fn fans(&self, uid: &str) -> Result<Vec<Value>, AppError> {
        self.social_list(uid, "fansPageInfo", "fansInfoList")
    }

    pub fn social_counts(&self, uid: &str) -> Result<Value, AppError> {
        let q = query_map(&[("uid", uid.to_string())]);
        let payload = self.req_get(
            &self.search_origin(),
            "/revision/user",
            &q,
            true,
            true,
            false,
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(invalid_home)?;
        let pick = |key: &str| {
            data.get(key)
                .and_then(|v| v.get("totalCount"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
        };
        Ok(json!({
            "following": pick("followingPageInfo"),
            "followers": pick("fansPageInfo"),
            "subscriptions": pick("subscriptionPageInfo"),
            "albums": pick("pubPageInfo"),
            "tracks": pick("trackPageInfo"),
        }))
    }

    fn profile_payload(&self, uid: &str) -> Result<Value, AppError> {
        let mut last_err: Option<AppError> = None;
        match self.req_get(
            &self.search_origin(),
            "/revision/my/getCurrentUserInfo",
            &BTreeMap::new(),
            true,
            true,
            false,
        ) {
            Ok(p)
                if p.get("data").map(|v| v.is_object()).unwrap_or(false)
                    || p.get("uid").is_some() =>
            {
                return Ok(p)
            }
            Ok(_) => {}
            Err(e) => last_err = Some(e),
        }
        let q = query_map(&[("uid", uid.to_string()), ("device", "android".to_string())]);
        match self.req_get(
            &self.mobile_origin(),
            "/mobile-user/user/detail",
            &q,
            true,
            true,
            false,
        ) {
            Ok(p)
                if p.get("data").map(|v| v.is_object()).unwrap_or(false)
                    || p.get("uid").is_some() =>
            {
                return Ok(p)
            }
            Ok(_) => {}
            Err(e) => last_err = Some(e),
        }
        Err(last_err
            .unwrap_or_else(|| AppError::new("profile_unavailable", "账号资料不可用", true)))
    }

    /// Public tracks published by an anchor (`queryAnchorTracksByPage`).
    pub fn user_tracks(&self, uid: &str, page: i32, page_size: i32) -> Result<Value, AppError> {
        if page < 1 || page > 10000 || page_size < 1 || page_size > 100 {
            return Err(AppError::new(
                "invalid_page",
                "无法继续翻页，请刷新后重试",
                true,
            ));
        }
        let id = xmly_identifier(uid)?;
        let q = query_map(&[
            ("anchorId", id.clone()),
            ("page", page.to_string()),
            ("pageSize", page_size.to_string()),
            ("asc", "false".to_string()),
        ]);
        let payload = self.request(
            "GET",
            WELFARE,
            "/m-revision/common/anchor/queryAnchorTracksByPage",
            &q,
            None,
            None,
            false,
            true,
            false,
            &BTreeMap::new(),
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(|| {
                AppError::new("invalid_anchor", "主播资料暂时无法读取，请重试", false)
            })?;
        let total = nonneg_int(data.get("totalCount")).unwrap_or(0).min(5000);
        let rows_arr = data
            .get("trackDetailInfos")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut items: Vec<Track> = Vec::new();
        for row in &rows_arr {
            let info = row
                .get("trackInfo")
                .filter(|v| v.is_object())
                .unwrap_or(row);
            let mut map = info.as_object().cloned().unwrap_or_default();
            let tid = map
                .get("id")
                .map(|v| json_text(Some(v)))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| text_of(row.get("id")));
            map.insert("trackId".to_string(), json!(tid));
            if !map.contains_key("cover_url") {
                let cov_str = text_of(map.get("cover"));
                let cov = cov_str.trim();
                if !cov.is_empty() {
                    map.insert("cover_url".to_string(), json!(cov));
                }
            }
            let hint_album = text_of(map.get("albumId"));
            if let Some(t) = track_from_api(&Value::Object(map), &hint_album) {
                items.push(t);
            }
        }
        let has_more = !items.is_empty() && page * page_size < total;
        Ok(
            json!({ "items": items, "page": page, "pageSize": page_size, "total": total, "hasMore": has_more }),
        )
    }

    pub fn user_tracks_default(&self, uid: &str) -> Result<Value, AppError> {
        self.user_tracks(uid, 1, 20)
    }

    /// Public albums published by a user (`/revision/user/pub`).
    pub fn user_albums(&self, uid: &str, page: i32, page_size: i32) -> Result<Value, AppError> {
        if page < 1 || page > 10000 || page_size < 1 || page_size > 100 {
            return Err(AppError::new(
                "invalid_page",
                "无法继续翻页，请刷新后重试",
                true,
            ));
        }
        let id = xmly_identifier(uid)?;
        let q = query_map(&[
            ("orderType", "2".to_string()),
            ("uid", id),
            ("page", page.to_string()),
            ("pageSize", page_size.to_string()),
        ]);
        let payload = self.request(
            "GET",
            &self.search_origin(),
            "/revision/user/pub",
            &q,
            None,
            None,
            false,
            true,
            false,
            &BTreeMap::new(),
        )?;
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .ok_or_else(|| {
                AppError::new("invalid_anchor", "主播资料暂时无法读取，请重试", false)
            })?;
        let total = nonneg_int(data.get("filterTotalCount"))
            .or_else(|| nonneg_int(data.get("totalCount")))
            .unwrap_or(0);
        let rows_arr = data
            .get("albumList")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut items = Vec::new();
        for row in &rows_arr {
            let mut map = row.as_object().cloned().unwrap_or_default();
            let album_id = map
                .get("id")
                .map(|v| json_text(Some(v)))
                .or_else(|| map.get("albumId").map(|v| json_text(Some(v))))
                .unwrap_or_default();
            map.insert("albumId".to_string(), json!(album_id));
            if !map.contains_key("nickname") {
                map.insert(
                    "nickname".to_string(),
                    json!(text_of(map.get("anchorNickName"))),
                );
            }
            if !map.contains_key("intro") {
                map.insert("intro".to_string(), json!(text_of(map.get("description"))));
            }
            if !map.contains_key("cover_url") {
                let cp = text_of(map.get("coverPath"));
                if let Some(c) = cdn_url(Some(&cp)) {
                    map.insert("cover_url".to_string(), json!(c));
                }
            }
            if !map.contains_key("totalCount") {
                map.insert(
                    "totalCount".to_string(),
                    json!(nonneg_int(map.get("trackCount")).unwrap_or(0)),
                );
            }
            if let Some(mut album) = super::client::album_from_api(&Value::Object(map), &album_id) {
                if album.title.is_empty() {
                    album.title = text_of(row.get("title"));
                }
                items.push(album);
            }
        }
        let has_more = if total > 0 {
            page * page_size < total
        } else {
            !items.is_empty() && items.len() as i32 >= page_size
        };
        Ok(
            json!({ "items": items, "page": page, "pageSize": page_size, "total": total, "hasMore": has_more }),
        )
    }

    pub fn user_albums_default(&self, uid: &str) -> Result<Value, AppError> {
        self.user_albums(uid, 1, 20)
    }

    // ------------------------------------------------- comment write helpers

    pub fn create_comment(&self, track_id: &str, content: &str) -> Result<(), AppError> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err(AppError::new("empty_comment", "请输入评论内容", true));
        }
        let ctx = self.context()?;
        let id = xmly_identifier(track_id)?;
        let form = query_map(&[
            ("uid", ctx.get("uid").cloned().unwrap_or_default()),
            ("token", ctx.get("token").cloned().unwrap_or_default()),
            ("setTop", "false".to_string()),
            ("topExpireTime", "0".to_string()),
            ("trackId", id),
            ("startTime", "0".to_string()),
            ("synchaos", "0".to_string()),
            ("endTime", "0".to_string()),
            ("content", trimmed.to_string()),
        ]);
        self.req_post_form(
            &self.mobile_origin(),
            "/comment-mobile/v1/create",
            &form,
            false,
            false,
        )?;
        Ok(())
    }

    pub fn set_comment_liked(
        &self,
        track_id: &str,
        comment_id: &str,
        liked: bool,
    ) -> Result<(), AppError> {
        let ctx = self.context()?;
        let form = query_map(&[
            ("uid", ctx.get("uid").cloned().unwrap_or_default()),
            ("islike", liked.to_string()),
            ("trackId", xmly_identifier(track_id)?),
            ("commentId", xmly_identifier(comment_id)?),
            ("device", "android".to_string()),
        ]);
        self.req_post_form(
            &self.mobile_origin(),
            "/comment-mobile/like",
            &form,
            false,
            false,
        )?;
        Ok(())
    }

    pub fn delete_comment(
        &self,
        track_id: &str,
        comment_id: &str,
        owner_uid: Option<&str>,
    ) -> Result<(), AppError> {
        let ctx = self.context()?;
        let my_uid = ctx.get("uid").map(|s| s.as_str()).unwrap_or("");
        if let Some(owner) = owner_uid {
            if !owner.is_empty() && owner != my_uid {
                return Err(AppError::new(
                    "permission_denied",
                    "只能删除当前账号自己的评论",
                    true,
                ));
            }
        }
        let form = query_map(&[
            ("trackId", xmly_identifier(track_id)?),
            ("commentId", xmly_identifier(comment_id)?),
            ("device", "android".to_string()),
        ]);
        self.req_post_form(
            &self.mobile_origin(),
            &format!("/mobile/comment/delete/{}", local_now_ms()),
            &form,
            false,
            false,
        )?;
        Ok(())
    }
}
