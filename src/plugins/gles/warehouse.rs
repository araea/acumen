//! The only warehouse actions are sign-in, plant selection, and a read-only list.
use super::{Credentials, Failure, Profile, Result};
use chrono::{DateTime, Duration, FixedOffset, NaiveDateTime, Utc};
use reqwest::{Client, Url};
use rsa::{BigUint, Pkcs1v15Encrypt, RsaPublicKey, rand_core::OsRng, traits::PublicKeyParts};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::sync::LazyLock;
use std::time::Duration as Timeout;

const PAGE_SIZE: usize = 50;
const MAX_PAGES: usize = 40;
const BODY_CAP: usize = 2_000_000;
const SESSION: Failure = Failure("仓库会话已失效");
const RESPONSE: Failure = Failure("仓库响应无法识别");
const PARTIAL: Failure = Failure("仓库分页不完整或列表有变动");
const NETWORK: Failure = Failure("仓库不可达或请求超时");
const WIFI: Failure = Failure("不在授权的仓库 Wi-Fi，或无法读取 Wi-Fi 状态");

#[derive(Deserialize)]
struct Wifi {
    ssid: String,
    bssid: String,
    ip: Ipv4Addr,
    supplicant_state: String,
}

fn wifi_ip(wifi: &Wifi, profile: &Profile) -> Result<Ipv4Addr> {
    if wifi.ssid != profile.wifi_ssid
        || !wifi.bssid.eq_ignore_ascii_case(&profile.wifi_bssid)
        || wifi.supplicant_state != "COMPLETED"
        || !(wifi.ip.is_private() || wifi.ip.is_link_local())
    {
        return Err(WIFI);
    }
    Ok(wifi.ip)
}

async fn trusted_ip(profile: &Profile) -> Result<Ipv4Addr> {
    let output = tokio::time::timeout(
        Timeout::from_secs(4),
        tokio::process::Command::new("termux-wifi-connectioninfo")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| WIFI)?
    .map_err(|_| WIFI)?;
    if !output.status.success() || output.stdout.len() > 8192 {
        return Err(WIFI);
    }
    wifi_ip(
        &serde_json::from_slice(&output.stdout).map_err(|_| WIFI)?,
        profile,
    )
}

pub(super) struct Warehouse {
    origin: Url,
    network: Ipv4Addr,
    credentials: Credentials,
    http: Client,
    signed_in: bool,
}

impl Warehouse {
    fn new(
        profile: &Profile,
        origin: Url,
        network: Ipv4Addr,
        credentials: Credentials,
    ) -> Result<Self> {
        let builder = if origin.scheme() == "https" {
            crate::http::builder()
        } else {
            Client::builder()
        };
        #[cfg(any(target_os = "android", target_os = "linux"))]
        let builder = builder.interface(&profile.wifi_interface);
        #[cfg(not(any(target_os = "android", target_os = "linux")))]
        let builder = return Err(WIFI);
        let http = builder
            .local_address(std::net::IpAddr::V4(network))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .cookie_store(true)
            .connect_timeout(Timeout::from_secs(4))
            .timeout(Timeout::from_secs(8))
            .build()
            .map_err(|_| NETWORK)?;
        Ok(Self {
            origin,
            network,
            credentials,
            http,
            signed_in: false,
        })
    }

    async fn request(
        &self,
        profile: &Profile,
        path: &str,
        query: &[(&str, &str)],
        form: &[(&str, &str)],
    ) -> Result<String> {
        // Recheck even between pages; the socket is independently bound to the WLAN device/IP.
        if trusted_ip(profile).await? != self.network {
            return Err(WIFI);
        }
        let mut url = self.origin.join(path).map_err(|_| RESPONSE)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut request = if form.is_empty() {
            self.http.get(url)
        } else {
            self.http.post(url).form(form)
        };
        if path != "/login" {
            request = request
                .header("X-Requested-With", "XMLHttpRequest")
                .header("Accept", "application/json, text/javascript, */*; q=0.01");
        }
        let mut response = request.send().await.map_err(|_| NETWORK)?;
        let status = response.status();
        if status.is_redirection() || matches!(status.as_u16(), 401 | 403) {
            return Err(SESSION);
        }
        if status.as_u16() != 200 {
            return Err(NETWORK);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
            if chunk.len() > BODY_CAP - body.len() {
                return Err(RESPONSE);
            }
            body.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(body).map_err(|_| RESPONSE)?;
        if path != "/login" && text.contains("id=\"loginInnerContainer\"") {
            return Err(SESSION);
        }
        Ok(text)
    }

    async fn login(&mut self, profile: &Profile) -> Result<()> {
        self.request(profile, "/login", &[], &[]).await?;
        let key = self
            .request(profile, "/getRsaPublicxponent", &[], &[])
            .await?;
        let key: Value = serde_json::from_str(&key).map_err(|_| RESPONSE)?;
        let encrypted = encrypt_password(&key["data"], self.credentials.password.as_bytes())?;
        let home = self
            .request(
                profile,
                "/login",
                &[],
                &[
                    ("sn", &self.credentials.user),
                    ("password", &encrypted),
                    ("language", "lang_CN"),
                ],
            )
            .await?;
        if !home.contains("id=\"loginPlant\"") {
            return Err(Failure("仓库账号登录未成功"));
        }
        let selection = self
            .request(
                profile,
                "/sysmodule/maintabs",
                &[("loginPlant", &profile.factory)],
                &[],
            )
            .await?;
        serde_json::from_str::<Vec<Value>>(&selection).map_err(|_| RESPONSE)?;
        self.signed_in = true;
        Ok(())
    }

    async fn fetch(&self, profile: &Profile, from: &str, to: &str, collect: bool) -> Result<Scan> {
        let mut scan = Scan::default();
        let mut matches = BTreeMap::<String, (Document, bool)>::new();
        for (supplier, code) in profile
            .suppliers
            .iter()
            .map(|supplier| (&supplier.label, &supplier.code))
        {
            let mut paging = Pagination::default();
            for page in 1..=MAX_PAGES {
                let text = self
                    .request(
                        profile,
                        "/wmoutboundhead/list",
                        &[
                            ("documentCategory", "PDO"),
                            ("documentType", "ZGL1,LDC,BLDC"),
                            ("moduleid", "1358"),
                            ("paramwarehouseCode", &profile.factory),
                            ("paramstorageGroup", &profile.storage),
                            ("paramsupplierCode", code),
                            ("statusSearch", "0"),
                            ("paramoutboundState", "1"),
                            ("paramkanbanType", kanban_types(code)),
                            ("paramexternalDocument", ""),
                            ("paramcreateDatetime", from),
                            ("paramlastDatetime", to),
                            ("sort", "createDatetime"),
                            ("order", "desc"),
                            ("page", &page.to_string()),
                            ("rows", &PAGE_SIZE.to_string()),
                        ],
                        &[],
                    )
                    .await?;
                if text.trim().is_empty() {
                    return Err(SESSION);
                }
                let payload: Page = serde_json::from_str(&text).map_err(|_| RESPONSE)?;
                let complete = paging.accept(&payload)?;
                for row in &payload.rows {
                    if collect {
                        scan.observe(row, profile, code, supplier);
                    }
                    if let Some((doc, allowed)) = qualify(row, profile, code, supplier) {
                        if let Some((previous, previously_allowed)) = matches.get_mut(&doc.key) {
                            // If a document was read twice, a veto on either copy wins.
                            *previously_allowed &= allowed && previous.kanban == doc.kanban;
                            previous.suppliers.extend(doc.suppliers);
                            if previous.demand.is_empty() {
                                previous.demand = doc.demand;
                            }
                        } else {
                            matches.insert(doc.key.clone(), (doc, allowed));
                        }
                    }
                }
                if complete {
                    break;
                }
                if page == MAX_PAGES {
                    return Err(PARTIAL);
                }
            }
        }
        scan.reminders = matches
            .into_values()
            .filter_map(|(doc, allowed)| allowed.then_some(doc))
            .collect();
        Ok(scan)
    }
}

pub(super) async fn scan(
    session: &mut Option<Warehouse>,
    profile: &Profile,
    credential_path: std::path::PathBuf,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    collect: bool,
) -> Result<Scan> {
    let network = trusted_ip(profile).await?;
    let origin = profile.origin()?;
    let credentials = super::read_credentials(credential_path).await?;
    // Discard cookies after network/credentials changes and when the server expires the session.
    let shanghai = FixedOffset::east_opt(8 * 3600).unwrap();
    let time = |t: DateTime<Utc>| {
        t.with_timezone(&shanghai)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    };
    let (from, to) = (time(from), time(to));
    for _ in 0..2 {
        if session.as_ref().is_none_or(|s| {
            s.network != network || s.origin != origin || s.credentials != credentials
        }) {
            *session = Some(Warehouse::new(
                profile,
                origin.clone(),
                network,
                credentials.clone(),
            )?);
        }
        let active = session.as_mut().unwrap();
        if !active.signed_in
            && let Err(error) = active.login(profile).await
        {
            *session = None;
            return Err(error);
        }
        match active.fetch(profile, &from, &to, collect).await {
            Err(SESSION) => *session = None,
            result => return result,
        }
    }
    Err(SESSION)
}

pub(super) fn query_start(
    now: DateTime<Utc>,
    hours: u64,
    through: Option<DateTime<Utc>>,
) -> DateTime<Utc> {
    let recent = now - Duration::hours(hours as i64);
    through.map_or(recent, |through| {
        recent.min(through - Duration::minutes(15))
    })
}

fn encrypt_password(key: &Value, password: &[u8]) -> Result<String> {
    let hex_int = |name: &str, max_len| {
        key[name]
            .as_str()
            .filter(|s| s.len() <= max_len)
            .and_then(|s| BigUint::parse_bytes(s.as_bytes(), 16))
            .ok_or(RESPONSE)
    };
    let rsa = RsaPublicKey::new(hex_int("modulus", 1024)?, hex_int("public_exponent", 8)?)
        .map_err(|_| RESPONSE)?;
    // The legacy site may use a 1024-bit key. The session must still be on a trusted WLAN.
    if rsa.n().bits() < 1024 {
        return Err(RESPONSE);
    }
    let encrypted = rsa
        .encrypt(&mut OsRng, Pkcs1v15Encrypt, password)
        .map_err(|_| RESPONSE)?;
    // Match the verified Java client: positive hex integer, padded to an even number of digits.
    let first = encrypted
        .iter()
        .position(|b| *b != 0)
        .unwrap_or(encrypted.len() - 1);
    Ok(hex::encode(&encrypted[first..]))
}

#[derive(Deserialize)]
struct Page {
    success: bool,
    #[serde(deserialize_with = "number")]
    total: usize,
    rows: Vec<Value>,
}

fn number<'de, D: serde::Deserializer<'de>>(de: D) -> std::result::Result<usize, D::Error> {
    let value = Value::deserialize(de)?;
    scalar(&value).parse().map_err(serde::de::Error::custom)
}

#[derive(Default)]
struct Pagination {
    total: Option<usize>,
    seen: BTreeSet<String>,
}

impl Pagination {
    fn accept(&mut self, page: &Page) -> Result<bool> {
        if !page.success {
            return Err(RESPONSE);
        }
        if page.total > PAGE_SIZE * MAX_PAGES
            || self.total.is_some_and(|total| total != page.total)
            || page.rows.len() != PAGE_SIZE.min(page.total.saturating_sub(self.seen.len()))
        {
            return Err(PARTIAL);
        }
        self.total = Some(page.total);
        for row in &page.rows {
            if !row.is_object() {
                return Err(RESPONSE);
            }
            let id = field(row, "id");
            // Exact duplicate rows with no ID also indicate an unstable/overlapping page.
            let key = if id.is_empty() {
                row.to_string()
            } else {
                format!("id:{id}")
            };
            if !self.seen.insert(key) {
                return Err(PARTIAL);
            }
        }
        Ok(self.seen.len() == page.total)
    }
}

#[derive(Debug)]
pub(super) struct Document {
    pub key: String,
    pub created: Option<DateTime<Utc>>,
    kanban: String,
    demand: String,
    suppliers: BTreeSet<String>,
}

impl Document {
    pub(super) fn text(&self) -> String {
        let mut text = format!(
            "新排序单｜{}",
            self.suppliers
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("、")
        );
        if !self.kanban.is_empty() {
            text.push_str(&format!("｜看板号：{}", self.kanban));
        }
        if !self.demand.is_empty() {
            text.push_str(&format!("｜需求时间：{}", self.demand));
        }
        text
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn field(row: &Value, name: &str) -> String {
    scalar(&row[name])
}

fn blank(row: &Value, name: &str) -> bool {
    row.get(name)
        .is_none_or(|value| value.is_null() || value.as_str().is_some_and(|s| s.trim().is_empty()))
}

fn valid_kanban(value: &str) -> bool {
    static KNOWN: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[A-Z]{2,6}[0-9]{8,20}").unwrap());
    if let Some(hit) = KNOWN.find(value) {
        return hit.as_str() == value;
    }
    (8..=40).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && value.bytes().any(|b| b.is_ascii_uppercase())
        && value.bytes().filter(u8::is_ascii_digit).count() >= 6
}

fn kanban_types(supplier: &str) -> &'static str {
    match supplier {
        // 物产、乔路铭有选装排序拉动单；美辰只查 SOG。
        "574452" | "280088" => "SOG,SOO",
        _ => "SOG",
    }
}

fn supplier_name<'a>(code: &str, fallback: &'a str) -> &'a str {
    match code {
        "574452" => "物产",
        "280088" => "乔路铭",
        "576075" => "美辰",
        _ => fallback,
    }
}

fn in_scope(row: &Value, profile: &Profile, supplier: &str) -> bool {
    let request_status = field(row, "requestStatus");
    if field(row, "warehouseCode") != profile.factory
        || field(row, "storageGroup") != profile.storage
        || field(row, "documentCategory") != "PDO"
        || !kanban_types(supplier)
            .split(',')
            .any(|kind| kind == request_status)
    {
        return false;
    }
    blank(row, "supplierCode") || field(row, "supplierCode") == supplier
}

fn qualify(
    row: &Value,
    profile: &Profile,
    supplier: &str,
    label: &str,
) -> Option<(Document, bool)> {
    if !in_scope(row, profile, supplier) {
        return None;
    }
    let id = field(row, "id");
    let kanban = field(row, "externalDocument");
    if (!kanban.is_empty() && !valid_kanban(&kanban)) || id.len() > 256 {
        return None;
    }
    let key = if !id.is_empty() {
        format!("id:{id}")
    } else if !kanban.is_empty() {
        format!("kanban:{}:{}:{kanban}", profile.factory, profile.storage)
    } else {
        return None;
    };
    // Any error/hint is a veto, including HTML-wrapped 出库成功 and status=0.
    let allowed = pending(row);
    let demand = field(row, &profile.demand_time_field);
    let demand = if !profile.demand_time_field.is_empty()
        && demand.len() <= 64
        && !demand.contains(char::is_control)
    {
        demand
    } else {
        String::new()
    };
    Some((
        Document {
            key: super::digest(&key),
            created: local_date(&field(row, "createDatetime")),
            kanban,
            demand,
            suppliers: BTreeSet::from([supplier_name(supplier, label).to_string()]),
        },
        allowed,
    ))
}

fn pending(row: &Value) -> bool {
    field(row, "outboundStatus") == "0"
        && field(row, "closeDeliveryFlag") == "0"
        && blank(row, "pickCompleteTime")
        && blank(row, "actualDeliveryDate")
        && blank(row, "errorInfo")
}

#[derive(Default)]
pub(super) struct Scan {
    pub reminders: Vec<Document>,
    pub heads: BTreeMap<String, Option<Head>>,
    pub missing_ids: usize,
}

#[derive(PartialEq, Eq)]
pub(super) struct Head {
    pub kanban: Option<String>,
    pub supplier: String,
    pub kind: String,
    pub created: Option<DateTime<Utc>>,
    pub demand: Option<DateTime<Utc>>,
    pub state: &'static str,
    pub outbound_code: Option<String>,
}

fn local_date(value: &str) -> Option<DateTime<Utc>> {
    if value.len() != 19 {
        return None;
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
        .ok()?
        .and_local_timezone(FixedOffset::east_opt(8 * 3600)?)
        .single()
        .map(|t| t.to_utc())
}

impl Scan {
    fn observe(&mut self, row: &Value, profile: &Profile, code: &str, label: &str) {
        if !in_scope(row, profile, code) {
            return;
        }
        let id = field(row, "id");
        if id.is_empty() || id.len() > 256 || id.contains(char::is_control) {
            self.missing_ids += 1;
            return;
        }
        let kanban = field(row, "externalDocument");
        let outbound_code = field(row, "outboundStatus");
        // A date field with unverified semantics or a nonzero code is not proof of shipping.
        let state = if matches!(
            field(row, "errorInfo").as_str(),
            "出库成功" | "<b>出库成功</b>"
        ) {
            "shipped"
        } else if pending(row) {
            "pending"
        } else {
            "unverified"
        };
        let head = Head {
            kanban: valid_kanban(&kanban).then_some(kanban),
            supplier: supplier_name(code, label).to_owned(),
            kind: field(row, "requestStatus"),
            created: local_date(&field(row, "createDatetime")),
            demand: if profile.demand_time_field.is_empty() {
                None
            } else {
                local_date(&field(row, &profile.demand_time_field))
            },
            state,
            outbound_code: (!outbound_code.is_empty()
                && outbound_code.len() <= 8
                && outbound_code.bytes().all(|b| b.is_ascii_digit()))
            .then_some(outbound_code),
        };
        self.heads
            .entry(id)
            .and_modify(|old| {
                if old.as_ref() != Some(&head) {
                    *old = None;
                }
            })
            .or_insert_with(|| Some(head));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_pending_allowed_types_and_no_hint() {
        let profile = super::super::test_profile();
        let row = json!({"id": 42, "externalDocument": "KB202611230001", "warehouseCode": "1000",
            "storageGroup": "DEMO", "documentCategory": "PDO", "requestStatus": "SOG",
            "outboundStatus": 0, "closeDeliveryFlag": "0", "supplierCode": "100001"});
        let check =
            |r: &Value| qualify(r, &profile, "100001", "样例").is_some_and(|(_, allowed)| allowed);
        assert!(check(&row));
        for (key, value) in [
            ("outboundStatus", json!(2)),
            ("closeDeliveryFlag", json!(1)),
            ("errorInfo", json!("<b>出库成功</b>")),
            ("errorInfo", json!("其他异常")),
            ("requestStatus", json!("SO")),
            ("supplierCode", json!("OTHER")),
            ("warehouseCode", json!("OTHER")),
            ("storageGroup", json!("OTHER")),
        ] {
            let mut changed = row.clone();
            changed[key] = value;
            assert!(!check(&changed), "{key}");
        }
        let (doc, _) = qualify(&row, &profile, "100001", "样例").unwrap();
        assert_eq!(doc.text(), "新排序单｜样例｜看板号：KB202611230001");
    }

    #[test]
    fn optional_sort_is_limited_to_confirmed_suppliers() {
        let profile = super::super::test_profile();
        let mut row = json!({"id": 43, "externalDocument": "KB202611230002", "warehouseCode": "1000",
            "storageGroup": "DEMO", "documentCategory": "PDO", "requestStatus": "SOO",
            "outboundStatus": 0, "closeDeliveryFlag": "0"});
        let eligible = |row: &Value, code| {
            qualify(row, &profile, code, "样例").is_some_and(|(_, allowed)| allowed)
        };
        for code in ["574452", "280088"] {
            assert_eq!(kanban_types(code), "SOG,SOO");
            assert!(eligible(&row, code));
        }
        assert_eq!(kanban_types("576075"), "SOG");
        assert_eq!(supplier_name("576075", "雾灯"), "美辰");
        assert!(!eligible(&row, "576075"));
        assert!(!eligible(&row, "100001"));
        row["requestStatus"] = json!("BLDC");
        assert!(!eligible(&row, "574452"));
    }

    #[test]
    fn ledger_head_uses_only_stable_id_and_observed_fields() {
        let profile = super::super::test_profile();
        let mut scan = Scan::default();
        let mut row = json!({"id":42,"externalDocument":"KB202611240001","warehouseCode":"1000",
            "storageGroup":"DEMO","documentCategory":"PDO","requestStatus":"SOG","outboundStatus":"0",
            "closeDeliveryFlag":"0","createDatetime":"2026-11-24 00:00:01","materialGroup":"DEMO"});
        scan.observe(&row, &profile, "100001", "样例");
        scan.observe(&row, &profile, "100001", "样例");
        let head = scan.heads["42"].as_ref().unwrap();
        assert_eq!(
            head.created.unwrap().to_rfc3339(),
            "2026-11-23T16:00:01+00:00"
        );
        assert!(head.demand.is_none());
        assert_eq!(head.state, "pending");
        row["outboundStatus"] = json!(3);
        row["actualDeliveryDate"] = json!("2026-11-24 00:03:01");
        let mut different = Scan::default();
        different.observe(&row, &profile, "100001", "样例");
        assert_eq!(different.heads["42"].as_ref().unwrap().state, "unverified");
        row["errorInfo"] = json!("出库成功");
        let mut completed = Scan::default();
        completed.observe(&row, &profile, "100001", "样例");
        assert_eq!(completed.heads["42"].as_ref().unwrap().state, "shipped");
        scan.observe(&row, &profile, "100001", "样例");
        assert!(scan.heads["42"].is_none());
        row["id"] = Value::Null;
        scan.observe(&row, &profile, "100001", "样例");
        assert_eq!(scan.missing_ids, 1);
    }

    #[test]
    fn partial_or_overlapping_pages_are_not_complete() {
        let page = |end: usize, start: usize, total| Page {
            total,
            success: true,
            rows: (start..end).map(|id| json!({"id": id})).collect(),
        };
        let mut pagination = Pagination::default();
        assert_eq!(pagination.accept(&page(50, 0, 51)), Ok(false));
        assert_eq!(pagination.accept(&page(51, 50, 51)), Ok(true));
        let mut pagination = Pagination::default();
        assert_eq!(pagination.accept(&page(49, 0, 51)), Err(PARTIAL));
        assert_eq!(pagination.accept(&page(50, 0, 51)), Ok(false));
        assert_eq!(pagination.accept(&page(50, 49, 51)), Err(PARTIAL));
    }

    #[test]
    fn identical_ssid_is_not_enough() {
        let profile = super::super::test_profile();
        let mut wifi = Wifi {
            ssid: profile.wifi_ssid.clone(),
            bssid: profile.wifi_bssid.clone(),
            supplicant_state: "COMPLETED".into(),
            ip: [192, 168, 10, 8].into(),
        };
        assert!(wifi_ip(&wifi, &profile).is_ok());
        wifi.bssid = "02:00:00:00:00:01".into();
        assert_eq!(wifi_ip(&wifi, &profile), Err(WIFI));
    }
}
