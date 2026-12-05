//! GLES 出库管理与「看板详情」使用的两个只读数据网格。
use anyhow::{Result, anyhow, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDateTime};
use reqwest::Client;
use rsa::{BigUint, Pkcs1v15Encrypt, RsaPublicKey, rand_core::OsRng};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct Session {
    http: Client,
    site: String,
}
pub const SUPPLIERS: [(&str, &str, &str); 3] = [
    ("574452", "物产", "SOG,SOO"),
    ("280088", "乔路铭", "SOG,SOO"),
    ("576075", "美辰", "SOG"),
];
pub fn local() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}
pub fn clock(ts: i64, fmt: &str) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|d| d.with_timezone(&local()).format(fmt).to_string())
        .unwrap_or_default()
}
fn field(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
fn time(s: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .ok()?
        .and_local_timezone(local())
        .single()
        .map(|t| t.timestamp())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Head {
    pub id: String,
    pub outbound: String,
    pub board: String,
    pub kind: String,
    pub part: String,
    pub created: i64,
    pub demand: String,
    pub suppliers: BTreeSet<String>,
    pub status: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Line {
    pub pos: String,
    pub code: String,
    pub name: String,
    pub qty: String,
    pub unit: String,
    pub supplier: String,
    pub csn: String,
    pub seq: String,
    pub location: String,
    #[serde(default)]
    pub ext_order: String,
    #[serde(default)]
    pub demand_group: String,
}
#[derive(Deserialize)]
struct Credentials {
    base_url: String,
    user: String,
    password: String,
}
static SESSION: Mutex<Option<Session>> = Mutex::const_new(None);
pub async fn invalidate() {
    *SESSION.lock().await = None;
}
pub async fn client() -> Result<Session> {
    let mut slot = SESSION.lock().await;
    if let Some(c) = slot.as_ref() {
        return Ok(c.clone());
    }
    let path = super::path("credentials.toml")?;
    let credentials: Credentials = toml::from_str(
        &tokio::fs::read_to_string(path)
            .await
            .map_err(|_| anyhow!("未设置本机 GLES 仓库账号"))?,
    )
    .map_err(|_| anyhow!("仓库账号文件格式不正确"))?;
    let c = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_store(true)
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(6))
        .build()?;
    let site = credentials.base_url.trim_end_matches('/');
    c.get(format!("{site}/login"))
        .send()
        .await?
        .error_for_status()?;
    let key: Value = c
        .get(format!("{site}/getRsaPublicxponent"))
        .send()
        .await?
        .json()
        .await?;
    let int = |k| {
        BigUint::parse_bytes(field(&key["data"], k).as_bytes(), 16)
            .ok_or(anyhow!("仓库登录公钥无效"))
    };
    let encrypted = RsaPublicKey::new(int("modulus")?, int("public_exponent")?)?.encrypt(
        &mut OsRng,
        Pkcs1v15Encrypt,
        credentials.password.as_bytes(),
    )?;
    let home = c
        .post(format!("{site}/login"))
        .form(&[
            ("sn", credentials.user),
            ("password", hex::encode(encrypted)),
            ("language", "lang_CN".into()),
        ])
        .send()
        .await?
        .text()
        .await?;
    ensure!(home.contains("id=\"loginPlant\""), "仓库登录未成功");
    c.get(format!("{site}/sysmodule/maintabs?loginPlant=1081"))
        .send()
        .await?
        .json::<Vec<Value>>()
        .await?;
    let session = Session {
        http: c,
        site: site.into(),
    };
    *slot = Some(session.clone());
    Ok(session)
}
async fn pages(c: &Session, path: &str, params: &[(&str, &str)]) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    let mut ids = BTreeSet::new();
    let mut total = None;
    for page in 1..=100 {
        let mut url = reqwest::Url::parse(&format!("{}/{path}", c.site))?;
        url.query_pairs_mut()
            .extend_pairs(params)
            .append_pair("page", &page.to_string())
            .append_pair("rows", "100");
        let r = c
            .http
            .get(url)
            .header("X-Requested-With", "XMLHttpRequest")
            .send()
            .await?;
        let data: Value = r
            .error_for_status()?
            .json()
            .await
            .map_err(|_| anyhow!("仓库会话失效或响应不是列表"))?;
        let n = field(&data, "total").parse::<usize>()?;
        let batch = data["rows"].as_array().ok_or(anyhow!("仓库返回缺少行"))?;
        ensure!(
            data["success"] == true
                && total.is_none_or(|old| old == n)
                && batch.len() == 100.min(n.saturating_sub(rows.len())),
            "列表分页变化，下一轮重查"
        );
        total = Some(n);
        for row in batch {
            let id = field(row, "id");
            ensure!(!id.is_empty() && ids.insert(id), "列表行重复或没有编号");
            rows.push(row.clone());
        }
        if rows.len() == n {
            return Ok(rows);
        }
    }
    bail!("查询超过分页上限")
}
pub async fn heads(from: i64, to: i64) -> Result<Vec<Head>> {
    let c = client().await?;
    let from = clock(from, "%F %T");
    let to = clock(to, "%F %T");
    let lists = futures_util::future::try_join_all(SUPPLIERS.iter().map(|&(code, name, kinds)| {
        let (c, from, to) = (&c, &from, &to);
        async move {
            let rows = pages(
                c,
                "wmoutboundhead/list",
                &[
                    ("documentCategory", "PDO"),
                    ("documentType", "ZGL1,LDC,BLDC"),
                    ("moduleid", "1358"),
                    ("paramwarehouseCode", "1081"),
                    ("paramstorageGroup", "YT01"),
                    ("paramsupplierCode", code),
                    ("statusSearch", ""),
                    ("paramoutboundState", ""),
                    ("paramkanbanType", kinds),
                    ("paramcreateDatetime", from),
                    ("paramlastDatetime", to),
                    ("sort", "createDatetime"),
                    ("order", "desc"),
                ],
            )
            .await?;
            Ok::<_, anyhow::Error>((code, name, kinds, rows))
        }
    }))
    .await?;
    let mut docs = BTreeMap::<String, Head>::new();
    for (code, name, kinds, rows) in lists {
        for row in rows {
            let f = |k| field(&row, k);
            let kind = f("requestStatus");
            if f("warehouseCode") != "1081"
                || f("storageGroup") != "YT01"
                || f("documentCategory") != "PDO"
                || !kinds.split(',').any(|k| k == kind)
                || ![String::new(), code.into()].contains(&f("supplierCode"))
            {
                continue;
            }
            let id = f("id");
            let outbound = f("outbound");
            ensure!(!outbound.is_empty(), "单头缺少出库单号");
            let created = time(&f("createDatetime")).ok_or(anyhow!("创建时间格式无法识别"))?;
            docs.entry(id.clone())
                .or_insert_with(|| Head {
                    id,
                    outbound,
                    board: f("externalDocument"),
                    kind,
                    part: f("materialGroup"),
                    created,
                    demand: f("lineEdgeNeedTime"),
                    suppliers: BTreeSet::new(),
                    status: f("outboundStatus"),
                })
                .suppliers
                .insert(name.into());
        }
    }
    Ok(docs.into_values().collect())
}
pub async fn lines(c: &Session, h: &Head) -> Result<Vec<Line>> {
    let rows = pages(
        c,
        "wmoutbounditem/list",
        &[("warehouseCode", "1081"), ("outbound", &h.outbound)],
    )
    .await?;
    let mut lines = Vec::new();
    for row in rows {
        let f = |k| field(&row, k);
        ensure!(
            f("outbound") == h.outbound && f("warehouseCode") == "1081",
            "看板明细与单头不符"
        );
        let Some(&(_, supplier, _)) = SUPPLIERS.iter().find(|&&(code, _, types)| {
            code == f("supplierCode") && types.split(',').any(|t| t == h.kind)
        }) else {
            continue;
        };
        if f("storageGroup") != "YT01" || f("kanbanType") != h.kind {
            continue;
        }
        lines.push(Line {
            pos: f("pxh"),
            code: f("materialCode"),
            name: f("materialText"),
            qty: if f("requestQuantity").is_empty() {
                f("demandQuantity")
            } else {
                f("requestQuantity")
            },
            unit: f("materialUom"),
            supplier: supplier.into(),
            csn: f("csn"),
            seq: f("productionSeqNo"),
            location: f("demandLocation"),
            ext_order: f("extOrder"),
            demand_group: f("demandStorageGroup"),
        });
    }
    lines.sort_by_key(|l| l.pos.parse::<u32>().unwrap_or(u32::MAX));
    Ok(lines)
}
