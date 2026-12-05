//! coretax-rs: prototipe sistem administrasi perpajakan (WP, SPT, billing) dengan Axum.
//! Penyimpanan in-memory. BUKAN pengganti Coretax DJP resmi.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::RwLock;
use uuid::Uuid;

#[derive(Debug)]
enum ApiError {
    BadRequest(String),
    NotFound(String),
    Conflict(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (code, msg) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m),
        };
        (code, Json(serde_json::json!({ "error": msg }))).into_response()
    }
}

type ApiResult<T> = Result<(StatusCode, Json<T>), ApiError>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum JenisWp {
    OrangPribadi,
    Badan,
}

#[derive(Debug, Clone, Serialize)]
struct WajibPajak {
    npwp: String,
    nama: String,
    jenis: JenisWp,
    terdaftar_pada: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum StatusSpt {
    Draft,
    Dikirim,
}

#[derive(Debug, Clone, Serialize)]
struct Spt {
    id: Uuid,
    npwp: String,
    tahun: i32,
    penghasilan_neto: i64,
    ptkp: i64,
    pkp: i64,
    pph_terutang: i64,
    kredit_pajak: i64,
    kurang_bayar: i64,
    status: StatusSpt,
    dikirim_pada: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum StatusBilling {
    Belum,
    Lunas,
}

#[derive(Debug, Clone, Serialize)]
struct Billing {
    kode: String,
    npwp: String,
    jenis_setoran: String,
    jumlah: i64,
    status: StatusBilling,
    dibayar_pada: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Store {
    wp: HashMap<String, WajibPajak>,
    spt: HashMap<Uuid, Spt>,
    billing: HashMap<String, Billing>,
    seq: u64,
}

type Shared = Arc<RwLock<Store>>;

fn valid_npwp(s: &str) -> bool {
    (s.len() == 15 || s.len() == 16) && s.chars().all(|c| c.is_ascii_digit())
}

/// Tarif Pasal 17 UU PPh (orang pribadi): 5% s.d. 60 jt, 15% s.d. 250 jt,
/// 25% s.d. 500 jt, 30% s.d. 5 miliar, 35% di atasnya. Verifikasi tarif terbaru sebelum dipakai.
fn pph_op(pkp: i64) -> i64 {
    let layers: [(i64, i64); 4] = [
        (60_000_000, 5),
        (250_000_000, 15),
        (500_000_000, 25),
        (5_000_000_000, 30),
    ];
    let mut sisa = pkp.max(0);
    let mut batas_bawah = 0_i64;
    let mut pajak = 0_i64;
    for (batas, persen) in layers {
        let lebar = batas - batas_bawah;
        let kena = sisa.min(lebar);
        pajak += kena * persen / 100;
        sisa -= kena;
        batas_bawah = batas;
        if sisa == 0 {
            return pajak;
        }
    }
    pajak + sisa * 35 / 100
}

#[derive(Deserialize)]
struct RegisterWp {
    npwp: String,
    nama: String,
    jenis: JenisWp,
}

async fn register_wp(State(db): State<Shared>, Json(req): Json<RegisterWp>) -> ApiResult<WajibPajak> {
    if !valid_npwp(&req.npwp) {
        return Err(ApiError::BadRequest("NPWP harus 15 atau 16 digit angka".into()));
    }
    if req.nama.trim().is_empty() {
        return Err(ApiError::BadRequest("nama wajib diisi".into()));
    }
    let mut s = db.write().await;
    if s.wp.contains_key(&req.npwp) {
        return Err(ApiError::Conflict("NPWP sudah terdaftar".into()));
    }
    let wp = WajibPajak {
        npwp: req.npwp.clone(),
        nama: req.nama.trim().to_string(),
        jenis: req.jenis,
        terdaftar_pada: Utc::now(),
    };
    s.wp.insert(req.npwp, wp.clone());
    Ok((StatusCode::CREATED, Json(wp)))
}

async fn get_wp(State(db): State<Shared>, Path(npwp): Path<String>) -> ApiResult<WajibPajak> {
    let s = db.read().await;
    s.wp.get(&npwp)
        .cloned()
        .map(|w| (StatusCode::OK, Json(w)))
        .ok_or_else(|| ApiError::NotFound("WP tidak ditemukan".into()))
}

#[derive(Deserialize)]
struct BuatSpt {
    npwp: String,
    tahun: i32,
    penghasilan_neto: i64,
    ptkp: i64,
    kredit_pajak: i64,
}

async fn buat_spt(State(db): State<Shared>, Json(req): Json<BuatSpt>) -> ApiResult<Spt> {
    if req.penghasilan_neto < 0 || req.ptkp < 0 || req.kredit_pajak < 0 {
        return Err(ApiError::BadRequest("nilai tidak boleh negatif".into()));
    }
    let mut s = db.write().await;
    let wp = s
        .wp
        .get(&req.npwp)
        .ok_or_else(|| ApiError::NotFound("WP tidak ditemukan".into()))?;
    if wp.jenis != JenisWp::OrangPribadi {
        return Err(ApiError::BadRequest("prototipe baru mendukung SPT orang pribadi".into()));
    }
    let sudah = s
        .spt
        .values()
        .any(|x| x.npwp == req.npwp && x.tahun == req.tahun && x.status == StatusSpt::Dikirim);
    if sudah {
        return Err(ApiError::Conflict("SPT tahun tersebut sudah dikirim".into()));
    }
    let pkp = (req.penghasilan_neto - req.ptkp).max(0);
    let pph = pph_op(pkp);
    let spt = Spt {
        id: Uuid::new_v4(),
        npwp: req.npwp,
        tahun: req.tahun,
        penghasilan_neto: req.penghasilan_neto,
        ptkp: req.ptkp,
        pkp,
        pph_terutang: pph,
        kredit_pajak: req.kredit_pajak,
        kurang_bayar: pph - req.kredit_pajak,
        status: StatusSpt::Draft,
        dikirim_pada: None,
    };
    s.spt.insert(spt.id, spt.clone());
    Ok((StatusCode::CREATED, Json(spt)))
}

async fn get_spt(State(db): State<Shared>, Path(id): Path<Uuid>) -> ApiResult<Spt> {
    let s = db.read().await;
    s.spt
        .get(&id)
        .cloned()
        .map(|x| (StatusCode::OK, Json(x)))
        .ok_or_else(|| ApiError::NotFound("SPT tidak ditemukan".into()))
}

async fn kirim_spt(State(db): State<Shared>, Path(id): Path<Uuid>) -> ApiResult<Spt> {
    let mut s = db.write().await;
    let spt = s
        .spt
        .get_mut(&id)
        .ok_or_else(|| ApiError::NotFound("SPT tidak ditemukan".into()))?;
    if spt.status == StatusSpt::Dikirim {
        return Err(ApiError::Conflict("SPT sudah dikirim".into()));
    }
    spt.status = StatusSpt::Dikirim;
    spt.dikirim_pada = Some(Utc::now());
    Ok((StatusCode::OK, Json(spt.clone())))
}

#[derive(Deserialize)]
struct BuatBilling {
    npwp: String,
    jenis_setoran: String,
    jumlah: i64,
}

async fn buat_billing(State(db): State<Shared>, Json(req): Json<BuatBilling>) -> ApiResult<Billing> {
    if req.jumlah <= 0 {
        return Err(ApiError::BadRequest("jumlah harus > 0".into()));
    }
    let mut s = db.write().await;
    if !s.wp.contains_key(&req.npwp) {
        return Err(ApiError::NotFound("WP tidak ditemukan".into()));
    }
    s.seq += 1;
    let kode = format!("{:015}", 800_000_000_000_000u64 + s.seq);
    let b = Billing {
        kode: kode.clone(),
        npwp: req.npwp,
        jenis_setoran: req.jenis_setoran,
        jumlah: req.jumlah,
        status: StatusBilling::Belum,
        dibayar_pada: None,
    };
    s.billing.insert(kode, b.clone());
    Ok((StatusCode::CREATED, Json(b)))
}

async fn bayar_billing(State(db): State<Shared>, Path(kode): Path<String>) -> ApiResult<Billing> {
    let mut s = db.write().await;
    let b = s
        .billing
        .get_mut(&kode)
        .ok_or_else(|| ApiError::NotFound("kode billing tidak ditemukan".into()))?;
    if b.status == StatusBilling::Lunas {
        return Err(ApiError::Conflict("billing sudah lunas".into()));
    }
    b.status = StatusBilling::Lunas;
    b.dibayar_pada = Some(Utc::now());
    Ok((StatusCode::OK, Json(b.clone())))
}

#[derive(Serialize)]
struct Ringkasan {
    npwp: String,
    jumlah_spt_dikirim: usize,
    jumlah_spt_draft: usize,
    total_billing_lunas: i64,
    total_billing_belum: i64,
}

async fn ringkasan(State(db): State<Shared>, Path(npwp): Path<String>) -> ApiResult<Ringkasan> {
    let s = db.read().await;
    if !s.wp.contains_key(&npwp) {
        return Err(ApiError::NotFound("WP tidak ditemukan".into()));
    }
    let dikirim = s.spt.values().filter(|x| x.npwp == npwp && x.status == StatusSpt::Dikirim).count();
    let draft = s.spt.values().filter(|x| x.npwp == npwp && x.status == StatusSpt::Draft).count();
    let sum = |st: StatusBilling| -> i64 {
        s.billing.values().filter(|b| b.npwp == npwp && b.status == st).map(|b| b.jumlah).sum()
    };
    Ok((
        StatusCode::OK,
        Json(Ringkasan {
            npwp: npwp.clone(),
            jumlah_spt_dikirim: dikirim,
            jumlah_spt_draft: draft,
            total_billing_lunas: sum(StatusBilling::Lunas),
            total_billing_belum: sum(StatusBilling::Belum),
        }),
    ))
}

fn app(db: Shared) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/wp", post(register_wp))
        .route("/api/wp/:npwp", get(get_wp))
        .route("/api/wp/:npwp/ringkasan", get(ringkasan))
        .route("/api/spt", post(buat_spt))
        .route("/api/spt/:id", get(get_spt))
        .route("/api/spt/:id/kirim", post(kirim_spt))
        .route("/api/billing", post(buat_billing))
        .route("/api/billing/:kode/bayar", post(bayar_billing))
        .with_state(db)
}

#[tokio::main]
async fn main() {
    let db: Shared = Arc::new(RwLock::new(Store::default()));
    let addr = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:3000".into());
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("gagal bind");
    println!("coretax-rs berjalan di http://{addr}");
    axum::serve(listener, app(db)).await.expect("server error");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npwp_valid() {
        assert!(valid_npwp("1234567890123456"));
        assert!(valid_npwp("123456789012345"));
        assert!(!valid_npwp("12345"));
        assert!(!valid_npwp("12345678901234a6"));
    }

    #[test]
    fn tarif_progresif() {
        assert_eq!(pph_op(0), 0);
        assert_eq!(pph_op(60_000_000), 3_000_000);
        assert_eq!(pph_op(250_000_000), 3_000_000 + 28_500_000);
        assert_eq!(pph_op(500_000_000), 3_000_000 + 28_500_000 + 62_500_000);
    }
}
