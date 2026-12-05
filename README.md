# coretax-rs (prototipe)

API administrasi pajak sederhana: registrasi WP, SPT Tahunan OP, billing/pembayaran.
Bukan Coretax DJP resmi; data in-memory; tanpa autentikasi.

## Jalankan
    cargo test
    cargo run

Untuk online, set BIND=0.0.0.0:PORT.

## Contoh
    curl -X POST localhost:3000/api/wp -H 'content-type: application/json' \
      -d '{"npwp":"1234567890123456","nama":"Budi","jenis":"orang_pribadi"}'
    curl -X POST localhost:3000/api/spt -H 'content-type: application/json' \
      -d '{"npwp":"1234567890123456","tahun":2025,"penghasilan_neto":200000000,"ptkp":54000000,"kredit_pajak":5000000}'
    curl -X POST localhost:3000/api/spt/<id>/kirim
    curl -X POST localhost:3000/api/billing -H 'content-type: application/json' \
      -d '{"npwp":"1234567890123456","jenis_setoran":"PPh 29","jumlah":10000000}'
    curl -X POST localhost:3000/api/billing/<kode>/bayar
    curl localhost:3000/api/wp/1234567890123456/ringkasan
