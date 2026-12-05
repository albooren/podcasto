<p align="center">
  <img src="assets/icon/podcasto-256.png" width="128" height="128" alt="Podcasto ikonu: kayıt noktalı P harfi">
</p>

<h1 align="center">Podcasto</h1>

macOS için Rust ile yazılmış, çok kanallı bir podcast kayıt uygulaması.

Hedef bir **double-ender** kayıt sistemi:
- Her katılımcının cihazı kendi sesini yüksek kalitede yerel olarak kaydeder.
- Kayıtlar oturum sonunda host'un Mac'inde birleştirilir.
- Uzak katılımcılar yalnızca native uygulama üzerinden katılır, tarayıcıdan katılım yok.

Bu depo şu an projenin ilk parçasını içeriyor: **yerel kayıt çekirdeği** ve onu kullanan `podcasto` komut satırı aracı.

> **Durum:** Erken geliştirme. Yerel ses kaydı çalışıyor ve gerçek mikrofonla doğrulandı. Uzak katılım, video ve birleştirme henüz yok, bkz. [Yol haritası](#yol-haritası).

---

## İçindekiler

- [Ne yapıyor?](#ne-yapıyor)
- [Gereksinimler](#gereksinimler)
- [Kurulum](#kurulum)
- [Hızlı başlangıç](#hızlı-başlangıç)
- [Komutlar](#komutlar)
- [Oturum klasörü](#oturum-klasörü)
- [Güvenilirlik](#güvenilirlik)
- [Mimari](#mimari)
- [Proje yapısı](#proje-yapısı)
- [Geliştirme](#geliştirme)
- [Bilinen sınırlar](#bilinen-sınırlar)
- [Yol haritası](#yol-haritası)

---

## Ne yapıyor?

- **Kanal başına ayrı dosya.** Bir ses kartının her giriş kanalını ayrı bir mono WAV dosyasına kaydeder. Format sabittir: 48 kHz, 24-bit PCM.
- **Kayıt kaybı önleme:**
  - Dosya başlıkları ve oturum bilgisi saniyede bir diske yazılır.
  - Süreç öldürülse bile (`kill -9`) diske ulaşmış ses `podcasto repair` ile geri alınır.
- **Kesintisiz zaman çizgisi.** Yazıcı yetişemezse kaybolan karelerin yerine sessizlik yazılır. Böylece izler birbirine göre kaymaz. Kaybın yeri ve süresi `session.json`'a kaydedilir.
- **Sessiz kayda karşı koruma.** macOS mikrofon izni olmayan uygulamaya hata vermez, sessizlik verir. Podcasto:
  - izin reddedilmişse kaydı hiç başlatmaz;
  - 3 saniye boyunca yalnızca dijital sıfır gelirse kaydı başarısız olarak durdurur.
- **Senkron için zaman damgası.** İlk ses bloğunun geldiği an, uyku sırasında da ilerleyen monotonik bir saatle (`mach_continuous_time`) kaydedilir. Bu değer, ileride cihazlar arası hizalamanın girdisi olacak.

## Gereksinimler

| | |
|---|---|
| İşletim sistemi | macOS 11 veya üstü; Apple silicon ve Intel. Ses girişi CoreAudio, izin kontrolü AVFoundation ile yapılıyor. İmzalı sürüm macOS 11 hedefiyle derleniyor, ama yalnızca geliştirme Mac'inde denendi. Başka platform desteklenmiyor. |
| Rust (kaynaktan derlerken) | **1.89** veya üstü. Bu minimum sürüm test edildi: 1.89.0'da tüm testler geçiyor. 1.88 derleyemiyor, çünkü `File::try_lock` o sürümde henüz kararlı değil. `Cargo.toml` içinde `rust-version = "1.89"` olarak tanımlı. |
| Mikrofon izni | Kaydı başlatan uygulamanın izni gerekir. CLI için bu, kullandığınız terminal uygulamasıdır (Terminal, iTerm, VS Code…). |

## Kurulum

### İmzalı sürüm (önerilen)

**[Sürümler sayfasından indirin](https://github.com/albooren/podcasto/releases)**: her sürümde DMG ve SHA-256 özeti var.

`Podcasto-<sürüm>.dmg` tek bir universal dosya içerir: Apple silicon ve Intel Mac'lerin ikisinde de çalışır. Dosya Developer ID ile imzalı ve Apple tarafından onaylanmış (notarized); Gatekeeper uyarısı vermeden açılır.

1. DMG'yi açın.
2. `podcasto` dosyasını `PATH` içindeki bir klasöre kopyalayın:
   ```sh
   sudo mkdir -p /usr/local/bin
   sudo cp /Volumes/Podcasto-*/podcasto /usr/local/bin/
   podcasto --version
   ```
3. İlk kayıtta macOS, terminal uygulamanız için mikrofon izni ister.

İmzayı kendiniz kontrol etmek isterseniz:

```sh
codesign -dvv /usr/local/bin/podcasto   # Authority=Developer ID Application: …
spctl --assess --type open --context context:primary-signature -v Podcasto-*.dmg   # accepted, Notarized Developer ID
```

### Kaynaktan

```sh
git clone git@github.com:albooren/podcasto.git
cd podcasto
cargo build --release
# İkili dosya: target/release/podcasto
```

Bunun yerine `cargo install --path apps/podcasto-cli` ile `podcasto` komutunu `PATH`'e de kurabilirsiniz.

## Hızlı başlangıç

```sh
# 1. Girişleri listele (* = sistemin varsayılan girişi)
podcasto devices
# * MacBook Pro Mikrofonu  1 ch  44100, 48000, 88200, 96000 Hz
#   MOTIV Mix Virtual  2 ch  48000 Hz

# 2. Varsayılan mikrofondan 5 saniye kaydet
podcasto record --duration 5 --out ~/Desktop/podcasto-test

# 3. İki kanallı ses kartından, etiketli izlerle, Ctrl-C'ye kadar kaydet
podcasto record --device "MOTIV" --labels "Sen,Çağrı" --out ~/Podcasts/bolum-12
```

Örnek çıktı:

```
Recording 2 channels from "MOTIV Mix Virtual" to /Users/…/bolum-12 — Ctrl-C to stop
Recorded 00:41:07.250, 118428000 frames, 0 dropped, state finished
```

İlk kayıtta macOS mikrofon izni isteyebilir. İzni verdikten sonra komutu tekrar çalıştırın. Sessizlik kontrolü, izin penceresi açıkken kaydı durdurmuş olabilir.

## Komutlar

### `podcasto devices`

Ses girişlerini listeler: ad, en fazla kanal sayısı ve desteklenen yaygın örnekleme hızları. Ayarları okunamayan bir cihaz listeyi bozmaz, `unavailable: <neden>` olarak gösterilir.

### `podcasto record`

| Seçenek | Açıklama |
|---|---|
| `--out <KLASÖR>` | **Zorunlu.** Oturum klasörü. Yoksa oluşturulur. Varsa boş olmalıdır, böylece eski kayıtların üzerine asla yazılmaz. Yolda boşluk ve Türkçe karakter olabilir. |
| `--device <AD>` | Giriş cihazı. Önce tam eşleşme, sonra büyük/küçük harf duyarsız tam eşleşme, sonra ad parçası aranır. Verilmezse sistemin varsayılan girişi kullanılır. |
| `--labels a,b,…` | İz etiketleri, kanal başına bir tane. Sayı kanal sayısıyla eşleşmelidir. Verilmezse `ch1`, `ch2`, … kullanılır. |
| `--duration <SANİYE>` | Bu kadar saniye sonra durur. Pozitif ve sonlu bir sayı olmalıdır. Verilmezse kayıt `Ctrl-C` ile durdurulur. |
| `--allow-silence` | Sessizlik kontrolünü kapatır. Boştayken tamamen sessizlik veren sanal cihazlar (ör. bir mikser bus'ı) için kullanın. |
| `--synthetic <N>` | Cihaz yerine N kanallı test tonu kaydeder. Kanal c, 220·c Hz sinüs çalar. `--device` ile birlikte kullanılamaz. |

Kayıt cihazın tüm giriş kanallarını alır ve her zaman 48 kHz'de yapılır. Cihaz 48 kHz desteklemiyorsa kayıt başlamaz ve desteklenen hızlar hata mesajında listelenir.

**Durdurma:**
- `Ctrl-C`, `kill` (SIGTERM) veya terminal penceresini kapatmak (SIGHUP) kaydı düzgün kapatır: kalan ses yazılır, dosyalar ve `session.json` tamamlanır.
- İkinci bir `Ctrl-C`, beklemeden çıkar (kod 130). Sonra `podcasto repair` çalıştırın.

**Çıkış kodları:**

| Kod | Anlamı |
|---|---|
| 0 | Kayıt tamamlandı (`state finished`). |
| 1 | Kayıt başlamadı. Örnekler: cihaz bulunamadı, klasör boş değil, mikrofon izni yok. |
| 2 | Kayıt başarısız bitti (`state failed`, nedeni `Stop reason:` satırında) ya da komut satırı hatalı. |
| 130 | İkinci `Ctrl-C` ile zorla çıkıldı. |

### `podcasto repair <KLASÖR>`

Düzgün kapatılamamış bir oturumu kurtarır (çökme, `kill -9`, elektrik kesintisi):

1. Her `track-*.wav` dosyasının başlığını diskteki tüm tam karelere göre yeniden yazar. Yarım kalan son kare atılır.
2. İzleri en kısa izin uzunluğuna kısaltır, böylece hepsi aynı karede biter.
3. `session.json` hâlâ `recording` diyorsa oturumun durumunu düzeltir:
   - Bir başlığın düzeltilmesi gerektiyse: `failed` / `recovered after unclean shutdown`.
   - Tüm izler zaten tamsa ve yalnızca son `session.json` yazımı kaybolduysa: `finished`.

```
track-01-sen.wav: 48000 → 74816 frames
track-02-cagri.wav: 48000 → 74816 frames
session.json: marked failed (recovered after unclean shutdown)
```

Davranış ayrıntıları:
- **Okunamayan dosya:** Onarım durmaz. Dosya hata olarak yazılır, kalanlar onarılır ve komut 1 koduyla çıkar.
- **Süren kayıt:** Kayıt sürerken çalıştırılırsa reddeder (`still being recorded`) ve hiçbir dosyaya dokunmaz.
- **Başka programların bilgileri:** Ses verisinin ardından gelen düzgün ek bilgilere (ör. bir başka programın eklediği metadata) dokunmaz.

## Oturum klasörü

```
bolum-12/
├── session.json
├── track-01-sen.wav
└── track-02-cagri.wav
```

**İz dosyaları:**
- Her iz mono, 48 kHz, 24-bit tam sayı PCM WAV dosyasıdır.
- Dosya adı `track-<kanal>-<etiket>.wav` biçimindedir:
  - Etiket küçük harfe çevrilir.
  - Türkçe harfler Latin karşılıklarına dönüştürülür (`Çağrı` → `cagri`, `İLKER Işık` → `ilker-isik`).
  - Diğer karakterler `-` olur.
  - Harf veya rakam içermeyen etiket `ch` olur.
- Dosyalar WAVE_FORMAT_EXTENSIBLE başlığıyla yazılır. QuickTime, `afinfo`, ffmpeg ve DAW'lar bu dosyaları açar. Python'un standart `wave` modülü açamaz.

**`session.json`** oturumun durumunu tutar. Kayıt sırasında saniyede bir, atomik olarak güncellenir: geçici dosyaya yazılır, diske zorlanır, sonra yeniden adlandırılır.

```json
{
  "format_version": 1,
  "device": "MOTIV Mix Virtual",
  "sample_rate": 48000,
  "bit_depth": 24,
  "tracks": [
    { "index": 1, "label": "Sen",   "file_name": "track-01-sen.wav" },
    { "index": 2, "label": "Çağrı", "file_name": "track-02-cagri.wav" }
  ],
  "started_at_unix_ms": 1796483410163,
  "first_callback_host_ns": 1972298260638166,
  "frames_written": 96480,
  "dropped_frames": 0,
  "gaps": [],
  "xruns": 0,
  "state": "finished",
  "stop_reason": null
}
```

| Alan | Anlamı |
|---|---|
| `started_at_unix_ms` | Kaydın başladığı duvar saati (Unix ms). |
| `first_callback_host_ns` | İlk ses bloğunun geldiği an. `mach_continuous_time` ile ölçülür, nanosaniye cinsindendir. |
| `frames_written` | Her izdeki kare sayısı. 48 000 kare = 1 saniye. |
| `dropped_frames` | Yazıcı yetişemediği için düşen kareler. Bu karelerin yerine sessizlik yazılır. |
| `gaps` | Sessizlik yazılan aralıklar: `{ "at_frame": …, "frames": … }`. |
| `xruns` | Ses kartının bildirdiği kesinti sayısı. Kaydı durdurmaz. |
| `state` | `recording`, `finished` veya `failed`. Kayıt sürerken ya da süreç öldürüldüyse `recording` kalır. |
| `stop_reason` | Başarısızlık nedeni. Kayıt 4 GiB sınırında durduysa bu sınırın açıklaması. Normal bitişte `null`. |

## Güvenilirlik

| Durum | Ne olur |
|---|---|
| Süreç öldürüldü (`kill -9`, çökme) | Başlıklar en fazla 1 saniye eskidir. Diske ulaşmış tüm ses `repair` ile kurtarılır. Kanal başına en fazla 8 KiB (~57 ms) henüz diske yazılmamış veri kaybolabilir. |
| `Ctrl-C` / SIGTERM / SIGHUP | Düzgün kapanış. Kayıp yok. |
| Mikrofon izni reddedilmiş | Kayıt başlamaz. Hata mesajı izin ayarının yerini gösterir. |
| İzin yok ama sistem bunu bildirmiyor, veya giriş kapalı | 3 s boyunca yalnızca dijital sıfır gelirse oturum `failed` olur. Gerekirse `--allow-silence` ile kapatılabilir. |
| Yazıcı geride kaldı (yavaş disk) | 2 saniyelik arabellek taşarsa düşen karelerin yerine sessizlik yazılır. Zaman çizgisi korunur ve kayıp `gaps` alanına yazılır. |
| Ses kartı kesintisi (xrun) | Sayılır, kayıt sürer. |
| Cihaz çıkarıldı veya akış geçersiz oldu | Oturum `failed` biter. O ana kadarki ses tam ve okunabilir kalır. |
| İz 4 GiB'a ulaştı (~8 sa 17 dk) | Kayıt temiz biçimde durur, `stop_reason` nedeni açıklar. |
| `session.json` yazılamadı | Ses kaydı sürer, sonraki denemede tekrar yazılır. Son yazım da başarısız olursa CLI uyarır, izler yine tamdır. |
| Yazma hatası izleri farklı uzunlukta bıraktı | Kapanışta öndeki iz kısaltılır, izler aynı karede biter. |
| Kayıt başlatılamadı | Oluşturulan dosyalar ve klasör silinir, aynı `--out` ile yeniden denenebilir. |

## Mimari

```
 CoreAudio giriş callback'i (gerçek zamanlı thread)
   │  f32, iç içe kanallar (interleaved)
   │  bellek ayırmaz, kilit almaz, I/O yapmaz
   ▼
 CaptureSink ── rtrb lock-free halka arabelleği (2 s) ──┐
   │  düşen kareleri ve konumlarını kaydeder (Gap)      │
   │                                                    ▼
   │                                      yazıcı thread ("podcasto-writer")
   │                                        • tam kareleri okur, kanallara ayırır
   │                                        • f32 → 24-bit tam sayı
   │                                        • boşluklara sessizlik yazar
   │                                        • her 1 s: başlıklar + session.json
   │                                        • sessizlik, 4 GiB ve hata kontrolleri
   ▼                                                    ▼
 SinkStats (atomik sayaçlar)                 track-NN-*.wav  +  session.json
```

- **Gerçek zamanlı güvenlik:** Ses callback'i yalnızca halka arabelleğe yazar ve atomik sayaçları artırır. Disk işleri, dönüşüm ve kontrollerin hepsi yazıcı thread'inde yapılır.
- **Ses kaynağı arayüzü:** Kaynaklar `AudioSource` trait'ini uygular:
  - `CpalSource`: gerçek cihaz, cpal ve CoreAudio üzerinden.
  - `SyntheticSource`: test tonu.
  - Testlerdeki fixture'lar: hata, sessizlik ve taşma senaryoları.
- **Repair ile çakışmama:** Kayıt sürerken iz dosyaları kilitli tutulur. Bu kilit yalnızca `repair` tarafından dikkate alınır. Süreç ölünce kilit kendiliğinden kalkar.

## Proje yapısı

```
Cargo.toml                    workspace (resolver 3, edition 2024)
crates/recorder/              kayıt kütüphanesi
  src/clock.rs                monotonik saat (mach_continuous_time)
  src/convert.rs              f32 → 24-bit, kanalları ayırma
  src/sink.rs                 gerçek zamanlı taraf: halka arabellek, sayaçlar, boşluklar
  src/engine.rs               Recorder: yazıcı thread, checkpoint, kapanış
  src/tracks.rs               iz dosyaları, dosya adları, eşit uzunlukta kapanış
  src/manifest.rs             session.json (atomik yazım)
  src/repair.rs               başlık onarımı ve kısaltma
  src/source.rs               AudioSource trait'i, SyntheticSource
  src/cpal_source.rs          CoreAudio girişi, cihaz listeleme ve seçimi
  src/permission.rs           macOS mikrofon izni (AVFoundation)
  src/error.rs                RecorderError
  tests/pipeline.rs           motor uçtan uca testleri
apps/podcasto-cli/            `podcasto` komut satırı aracı
  build.rs                    ikili dosyaya gömülen Info.plist
  tests/cli.rs                gerçek ikili dosyayla testler (SIGKILL/SIGTERM dahil)
assets/icon/                  ikon: podcasto.svg (ana çizim), AppIcon.icns, PNG
packaging/                    imza entitlement'ları
scripts/release.sh            imzalı ve notarized universal DMG
claudedocs/ux-tasarim.html    UX tasarımı: akışlar, durum makinesi, edge case'ler
docs/superpowers/plans/       uygulama planı
```

## İmzalı sürüm üretmek

[`scripts/release.sh`](scripts/release.sh) şu adımları sırayla yapar:

1. **Derleme:** `aarch64` ve `x86_64` için ayrı ayrı derler, `lipo` ile tek bir universal dosyada birleştirir. Derleme hedefi macOS 11.
2. **İmza:** Dosyayı Developer ID ile imzalar. İmzada hardened runtime ve Apple'ın güvenli zaman damgası bulunur. Mikrofon için [`packaging/podcasto.entitlements`](packaging/podcasto.entitlements) eklenir: hardened runtime bu izin olmadan mikrofon sesini engeller.
3. **Kontrol:** Team ID'si olmayan ya da mikrofon iznini taşımayan bir dosya yayınlanmaz.
4. **Paket:** Podcasto ikonlu bir DMG oluşturur ve imzalar.
5. **Notarization ve damga:** DMG'yi Apple'a onaya gönderir (`notarytool`) ve onay damgasını DMG'ye işler (`stapler`). Böylece DMG internet bağlantısı olmadan da doğrulanabilir.
6. **Doğrulama:** Gatekeeper değerlendirmesini çalıştırır ve SHA-256 özetini yazar.

```sh
DEVELOPER_ID="Developer ID Application: Ad Soyad (TEAMID)" \
NOTARY_PROFILE=<xcrun notarytool store-credentials ile kaydettiğiniz profil> \
scripts/release.sh
# Çıktı: dist/Podcasto-<sürüm>.dmg ve .sha256
```

Bunun için bir Apple Developer Program üyeliği, Keychain'de "Developer ID Application" sertifikası ve bir notarytool profili gerekir.

İkili dosyanın içine bir `Info.plist` gömülür ([`apps/podcasto-cli/build.rs`](apps/podcasto-cli/build.rs)). Bu dosya `com.alperenkisi.podcasto` paket kimliğini ve mikrofon kullanım açıklamasını taşır.

## Geliştirme

```sh
cargo test                                   # tüm testler
cargo +1.89.0 test --locked                  # minimum Rust sürümünde
cargo clippy --all-targets -- -D warnings    # uyarı kalmamalı
cargo fmt --check
```

Testler gerçek dosya sistemi ve gerçek `podcasto` ikili dosyasıyla çalışır, ses donanımı gerektirmez. Kapsananlar:
- `kill -9` sonrası onarım ve SIGTERM ile düzgün kapanış;
- taşma ve sessizlik dolgusu, yavaş yazıcı;
- 4 GiB sınırı (küçük bir sınırla simüle edilir);
- yazılamayan `session.json`;
- izin ve sessizlik kontrolü, cihaz listeleme kuralları.

Gerçek mikrofonla deneme:

```sh
cargo run -q -p podcasto-cli -- record --duration 5 --out ~/Desktop/podcasto-test
afinfo ~/Desktop/podcasto-test/track-01-ch1.wav
```

## Bilinen sınırlar

- **Elektrik kesintisi:** Ses verisi her checkpoint'te diske zorlanmaz (`fsync` yok). İşletim sisteminin henüz diske yazmadığı kısım kaybolabilir.
- **Uyku:** Kayıt sırasında Mac'in uykuya geçmesi engellenmiyor.
- **Disk alanı:** Kayıt öncesinde disk alanı kontrol edilmiyor.
- **Şifreleme:** Kayıtlar diskte şifrelenmiyor.
- **Zaman damgası hassasiyeti:** `first_callback_host_ns`, ilk callback'in çalıştığı andır, donanımın yakalama zaman damgası değildir. Cihazlar arası örnek düzeyinde hizalama için yeterli olup olmadığı ölçülmedi.
- **Örnekleme hızı:** 48 kHz'de açılan cihazın sistem genelindeki ayarının değişip değişmediği doğrulanmadı.
- **İzin reddi yolu:** Mikrofon izni *reddedilmiş* durumdaki engelleme yalnızca birim testleriyle doğrulandı, gerçek sistemde denenmedi.
- **Dosya kilidi:** Kilit yalnızca `repair`'e karşı korur. Başka programlar kayıt sürerken dosyalara yazabilir.

## Yol haritası

Tasarım, akışlar ve edge case'ler [`claudedocs/ux-tasarim.html`](claudedocs/ux-tasarim.html) dosyasında. Bu depodaki kayıt çekirdeği ilk adım. Sıradaki büyük parçalar:

1. **Uzak katılım (native uygulama):** Host'un Mac'i sunucu olur. Konuklar davet bağlantısıyla uygulamadan katılır, sesli ve isteğe bağlı 4K görüntülü. Canlı görüşme ile yerel kayıt ayrı tutulur.
2. **Ses ve görüntü için ayrı onay:** Katılımcı, görüntüsünün kaydedilmesini istemeden görüntülü görüşebilir.
3. **Host denetimleri:**
   - Herkesi sustur; kayıttan veya kurgudan çıkar.
   - Kamera kapat; talkback, solo, işaret koyma.
4. **Arka planda aktarım:** Yerel kayıtlar oturum sırasında parça parça host'a yüklenir (QUIC).
5. **Birleştirme:** Saat senkronu, çapraz korelasyon ve sürüklenme (drift) düzeltmesiyle tüm kayıtlar aynı zaman çizgisine hizalanır, ardından teslim paketi oluşturulur.
6. **Aynı oda kurulumları:** Tek bir ses kartı, birden fazla kamera (yakın planlar ve genel plan), otomatik kamera geçişi.
7. **Masaüstü arayüzü:** Host stüdyosu, konuk ekranı ve bekleme odası.

## Katkı

Hata bildirimleri ve pull request'ler memnuniyetle karşılanır. Göndermeden önce şunların hepsi temiz geçmeli:

```sh
cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check
```

Kod Rust 1.89 ile derlenmeye devam etmeli. Daha yeni bir dil veya kütüphane özelliği gerekiyorsa `rust-version`'ı ve bu README'yi birlikte güncelleyin.

## Lisans

İki lisanstan birini seçerek kullanabilirsiniz:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

Aksi açıkça belirtilmedikçe, bu projeye dahil edilmek üzere gönderdiğiniz her katkı, Apache-2.0 lisansında tanımlandığı şekliyle, ek koşul olmadan yukarıdaki iki lisansla lisanslanmış sayılır.
