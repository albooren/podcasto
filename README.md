<p align="center">
  <img src="assets/icon/podcasto-256.png" width="128" height="128" alt="Podcasto ikonu: kayıt noktalı P harfi">
</p>

<h1 align="center">Podcasto</h1>

macOS için Rust ile yazılmış, çok kanallı bir podcast kayıt uygulaması.

Hedef bir **double-ender** kayıt sistemi:
- Her katılımcının cihazı kendi sesini yüksek kalitede yerel olarak kaydeder.
- Kayıtlar oturum sonunda host'un Mac'inde birleştirilir.
- Uzak katılımcılar yalnızca native uygulama üzerinden katılır, tarayıcıdan katılım yok.

Bu depo şu an projenin ilk parçalarını içeriyor:
- **Podcasto.app:** yerel kayıt için stüdyo penceresi (SwiftUI). Kanal başına seviye göstergesi, kayıt sağlığı, işaretler (⌘M), basılı tutarak durdurma, yarım kalan kayıtları onarma.
- **Yerel kayıt çekirdeği** (Rust) ve onu kullanan `podcasto` komut satırı aracı.

> **Durum:** Erken geliştirme. Yerel ses kaydı çalışıyor ve CLI ile gerçek mikrofonla doğrulandı. Stüdyo uygulaması test sesiyle denendi; imzalı uygulamayla gerçek mikrofon kaydı henüz denenmedi. Uzak katılım, aktarım, birleştirme, yerel video kaydı ve aynı oda / çoklu kamera eklendi; bunlar otomatik testlerle ve tek Mac üzerinde denendi, iki gerçek Mac ve gerçek kamerayla denenmedi. Bkz. [Bilinen sınırlar](#bilinen-sınırlar) ve [Yol haritası](#yol-haritası).

---

## İçindekiler

- [Ne yapıyor?](#ne-yapıyor)
- [Gereksinimler](#gereksinimler)
- [Kurulum](#kurulum)
- [Stüdyo uygulaması](#stüdyo-uygulaması)
- [Uzak katılım](#uzak-katılım)
- [Birleştirme](#birleştirme)
- [Video](#video)
- [Aynı oda, birden çok kamera](#aynı-oda-birden-çok-kamera)
- [Hızlı başlangıç (CLI)](#hızlı-başlangıç-cli)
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
| İşletim sistemi | Uygulama: macOS 14 veya üstü. CLI: macOS 11 veya üstü. İkisi de Apple silicon ve Intel için universal derleniyor, ama yalnızca geliştirme Mac'inde denendi. Ses girişi CoreAudio, izin kontrolü AVFoundation ile yapılıyor. Başka platform desteklenmiyor. |
| Rust (kaynaktan derlerken) | **1.89** veya üstü. Bu minimum sürüm test edildi: 1.89.0'da tüm testler geçiyor. 1.88 derleyemiyor, çünkü `File::try_lock` o sürümde henüz kararlı değil. `Cargo.toml` içinde `rust-version = "1.89"` olarak tanımlı. |
| Mikrofon izni | Kaydı başlatan uygulamanın izni gerekir. Podcasto.app ilk açılışta ister. CLI için bu, kullandığınız terminal uygulamasıdır (Terminal, iTerm, VS Code…). |
| Swift (uygulamayı derlerken) | Xcode 16 veya üstü (Swift 6). |

## Kurulum

### İmzalı sürüm (önerilen)

**[Sürümler sayfasından indirin](https://github.com/albooren/podcasto/releases)**: her sürümde DMG ve SHA-256 özeti var.

`Podcasto-<sürüm>.dmg` universal bir `Podcasto.app` içerir: Apple silicon ve Intel Mac'lerin ikisinde de çalışır. Uygulama Developer ID ile imzalı ve Apple tarafından onaylanmış (notarized); Gatekeeper uyarısı vermeden açılır.

1. DMG'yi açın ve **Podcasto**'yu **Applications** klasörüne sürükleyin.
2. Podcasto'yu açın. İlk açılışta macOS mikrofon izni ister.

**Güncellemeler kendiliğinden gelir** (v0.3.0'dan itibaren; önceki sürümlerden bir kez elle güncelleyin):
- Podcasto yeni sürümü günde bir denetler ve arka planda indirir. İndirilen sürüm, imzası (EdDSA ve Developer ID) doğrulanınca uygulamadan çıkışta kurulur.
- Kayıt, görüşme, açık oda, konuk dosyası aktarımı ya da birleştirme sürerken güncelleme denetlenmez ve indirilmez. Bu sırada kaçan denetim, uygulama boşa çıkınca yapılır.
- **Podcasto → Güncellemeleri denetle…** ile elle denetlenir. Otomatik güncelleme Ayarlar'dan (⌘,) kapatılabilir.

> v0.1.0 sürümünün DMG'si yalnızca komut satırı aracını içerir; uygulama sonraki sürümle gelir.

Komut satırı aracı uygulamanın içindedir. `PATH`'e eklemek için:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Podcasto.app/Contents/Helpers/podcasto /usr/local/bin/podcasto
podcasto --version
```

İmzayı kendiniz kontrol etmek isterseniz:

```sh
codesign -dvv /Applications/Podcasto.app   # Authority=Developer ID Application: …
spctl --assess --type execute -v /Applications/Podcasto.app   # accepted, Notarized Developer ID
```

### Kaynaktan

```sh
git clone git@github.com:albooren/podcasto.git
cd podcasto
scripts/bundle-app.sh          # dist/Podcasto.app (ad-hoc imzalı, bu Mac için)
cargo build --release          # yalnızca CLI: target/release/podcasto
```

Bunun yerine `cargo install --path apps/podcasto-cli` ile `podcasto` komutunu `PATH`'e de kurabilirsiniz.

## Stüdyo uygulaması

```
┌────────────────┬ ● Kayıtta · 2 kanal · 1 konuk                       00:42:17  [İşaret] [■ Basılı tut] ┐
│ ● Stüdyo       │ BU MAC                    MOTIV Mix ↻ │  Davet  podcasto://join?…  [Kopyala]   │
│   Konuk davet │ (S) Sen     Kayıtta  ████████▌  −12 dB │  ┌ kamera ───────────────────────┐   │
│   Davete katıl │ (Ç) Çağrı   Kayıtta  ██████▌    −20 dB │  └───────────────────────────────┘   │
│   Kayıtlar   1 │ KONUKLAR                               │  İŞARETLER 00:12:04 Güzel an         │
│                │ (D) Deniz   3,1 GB geldi ███▌  [Sustur] [Çıkar] │  KAYIT SAĞLIĞI                │
│ Ayarlar        │ SON 5 DAKİKA  ▁▃▅▇▅▃▁ ▲ işaret       │  ● Disk 3 sa 10 dk yer var           │
└────────────────┴──────────────────────────────────────────────────────────────────────────┘
```

Soldaki kenar çubuğunda dört sayfa var; üstteki başlık her sayfada görünür. Başlıkta durum satırı, bölüm adı, süre ve o an yapılabilenler vardır: host için **Stüdyo düzeni**, **İşaret**, **Kaydı başlat** / basılı tutarak durdur; konuk olarak bir oturumdayken **Sustur** ve **Ayrıl** (kaydı host başlatır, bu Mac'ten host kaydı başlatılamaz).
- **Stüdyo:** her kanal ve her konuk adı, seviye göstergesi ve dB değeriyle geniş bir şerittir; konuşan kişinin şeridi yeşil çerçevelenir. Kanal şeridinde **Kayda dahil** kutusu ve ad alanı, giriş seçici "Bu Mac" başlığındadır. 4'ten fazla kanalda şeritler küçülür, sayfa kayar.
  - **Konuklar:** Oda açıksa her konuk bir şerittir. Bekleyen konukta **Kabul et** / **Reddet**, odadakinde **Sustur** / **Çıkar**, kayıt sırasında durum ve host'a gelen veri miktarı ("1,2 GB geldi") görünür.
  - **Kayda hazır mı?** Kayıttan önce giriş, konuklar, kameralar ve disk için ne hazır, ne eksik gösterilir. Kayıt sırasında yerini **Son 5 dakika** alır: herkesin seviyesi saniye saniye çizilir, işaretler turuncu bayrakla görünür.
  - **Davet kartı:** Oda kapalıyken **Odayı aç**; açıkken bağlantı, **Bağlantıyı kopyala**, **Adres…** (Konuk davet et sayfası) ve **Odayı kapat**; kayıt sırasında tek satır.
  - Kayıt bitince özet ve birleştirme aynı sayfada çıkar.
  - **Kamera önizlemesi:** Görüntü kaydı kapalıyken kameranın yerinde "Görüntü kaydı kapalı" yazar; **Görüntüyü aç** 1080p'yi açar ve macOS ilk seferde kamera izni ister. İzin reddedilmişse **Kamera iznini aç** Sistem Ayarları'nın kamera bölümünü açar. Görüntü kaydı açıksa kameralar kayıttan önce de görünür. Kadraj ve ışık kayıttan önce kontrol edilebilir. Stüdyo düzeninde birden çok kamera varsa her biri adıyla görünür ("Deniz · Kamera B"); bağlı olmayan kamera "Kamera bulunamadı" der. Kamera yalnızca Stüdyo sayfası açıkken ve uygulama öndeyken açıktır; uygulama arkadayken karede "Önizleme kapalı" yazar. Kayıt başlayınca aynı kamera kesintisiz kayda geçer. Her karenin altındaki **Kayda dahil** anahtarı o kameranın kayda girip girmeyeceğini belirler; kapalıysa kamera yalnızca önizlenir ve karede "Kayda girmeyecek" yazar. Hiçbir kamera dahil değilse kayıt yalnızca ses alır. Seçim her kamera için hatırlanır. Köşedeki göz düğmesi kamerayı kapatır; kare yerinde "Kamera kapalı" olarak kalır ve aynı düğmeyle yeniden açılır. Seçim hatırlanır; kayıt sırasında yalnızca önizleme kapanır, görüntü kaydı sürer. Bu Mac'ten konuk olarak bir oturuma katılırken ve görüntü kutusu işaretliyken stüdyo önizlemesi açılmaz; kamerayı o sırada konuk oturumu kullanır.
- **Konuk davet et:** oda, davet bağlantısı, bağlantıdaki adres (**Uygula**) ve konuk kontrolleri.
- **Davete katıl:** başka bir host'un oturumuna konuk olarak katılma. Katılmadan önce bağlantı, ad, kendi şeridin (mikrofon seçici ve seviye), onaylar ve kamera önizlemesi; görüşmede kendi şeridin, **Odadakiler** (önce "Stüdyo (host)", sonra diğer konuklar, canlı seviyeleriyle), **Host'a gönderim** (ses ve görüntü ayrı çubuk) ve kendi kameran. Oturum sürerken başka sayfaya geçmek görüşmeyi ve kaydı etkilemez.
- **Kayıtlar:** kayıt klasöründeki bütün kayıtlar, en yenisi üstte, durumlarıyla: *Yarım kaldı* (**Onar**), *Kayıt tamam* (**Birleştir**), *Birleştirildi*, *Kayıt başarısız*. Kenar çubuğundaki sayı yarım kalan kayıtları gösterir.

1. Bölüm adını yazın, giriş aygıtını seçin, kanallara ad verin (ör. "Sen", "Çağrı"). Kaydetmek istemediğiniz kanalların kutusunu kaldırın; örneğin Scarlett 2i2 4th Gen 4 kanal gösterir, ikisi bilgisayar sesinin geri döngüsüdür (loopback). Seçim her aygıt için hatırlanır; kaydedilen dosyalar kanal numarasını korur (`track-01-…`, `track-03-…`).
2. **Kaydı başlat** (⌘R). Üstteki kırmızı ışık yalnızca kayıt sürerken yanar.
3. Önemli anları **⌘M** ile işaretleyin; işaretin notunu kayıt sürerken yazabilirsiniz.
4. Durdurmak için düğmeyi **1 saniye basılı tutun**. Yanlışlıkla tıklama kaydı durdurmaz.
5. Bitince özet ve **Finder'da göster** çıkar.

- **Kayıt yeri:** `~/Music/Podcasto/<tarih saat> <bölüm adı>/`. Ayarlar'dan (⌘,) değiştirilebilir. Klasörün içeriği CLI ile aynıdır, bkz. [Oturum klasörü](#oturum-klasörü).
- **Kayıt sağlığı:** Kalan disk süresi (30 dakikanın altında sarı), kayıp örnekler, boşluklar ve aygıt kesintileri canlı gösterilir. Kayıt kendiliğinden durursa (izin yok, sessizlik, aygıt çıkarıldı, 4 GiB sınırı) nedeni yazılır; başarısız bir kayıt asla "tamamlandı" görünmez.
- **Yarım kalan kayıtlar:** Uygulama ya da Mac kayıt sırasında kapanırsa, sonraki açılışta bu kayıtlar Stüdyo'da ve **Kayıtlar** sayfasında listelenir ve **Onar** ile kurtarılır (`podcasto repair` ile aynı işlem).
- **Çıkış:** Kayıt sürerken çıkmak onay ister ve kaydı düzgün kapatır. Pencereyi kapatmak kaydı durdurmaz.
- **Mikrofonsuz deneme:** `PODCASTO_SYNTHETIC=2 /Applications/Podcasto.app/Contents/MacOS/Podcasto` iki kanallı test sesiyle açar.

## Uzak katılım

Uzaktaki konuklar oturuma **yalnızca Podcasto uygulamasıyla** katılır (tarayıcıdan katılım yok). Her kişi kendi Mac'inde kendi sesini kaydeder; canlı bağlantı yalnızca konuşmak ve oturumu yönetmek içindir. **Bağlantı kopsa da kayıt durmaz.**

**Host:**

1. **Konuk davet et** sayfasında **Oda aç**. Oda bir davet bağlantısı üretir (`podcasto://join?…`); **Kopyala** ile konuklara gönderin.
2. Bağlantıdaki adres varsayılan olarak bu Mac'in yerel ağ adresidir. Konuk başka bir ağdaysa adres alanına Tailscale adresinizi ya da yönlendirdiğiniz genel `ip:port` değerini yazıp **Uygula**'ya basın.
3. Bağlanan konuk **Beklemede** görünür. **Kabul** edilmeden ne duyar ne duyulur; **Reddet** onu geri çevirir.
4. **Kaydı başlat** kabul edilmiş tüm konuklarda yerel kaydı da başlatır, durdurmak hepsini durdurur, **⌘M** işaretleri konukların kaydına da yazılır.
5. Her konuğun durumu canlı görünür: *Bağlı*, *Kayıtta · süre*, *Kayıt bitti*, *Kayıt sorunu*, *Bağlantı koptu · son sinyal ss:dd:sn*.
6. **Sustur** konuğun canlı sesini kapatır; sesi yalnızca konuk kendisi açabilir. **Çıkar** konuğu oturumdan çıkarır; konuğun kayıtları kendi Mac'inde kalır.

**Konuk:**

1. Bağlantıya tıklayın ya da **Davete katıl** sayfasına (⌘J) yapıştırın.
2. Adınızı yazın, kayıt mikrofonunu seçin, seviye çubuğundan sesinizi kontrol edin, kulaklık takın.
3. Onay kutusunu işaretleyin: *"Sesin bu cihazda kaydedilir ve oturum sonunda host'a gönderilir."* İşaretlenmeden katılınamaz.
4. Host kabul edince görüşme başlar. Host kaydı başlatınca kayıt bu Mac'te `<tarih saat> <bölüm adı> (konuk)/` klasörüne yazılır.
5. Bağlantı koparsa kayıt sürer ve uygulama kendiliğinden yeniden bağlanır (0,5 sn'den 10 sn'ye kadar artan aralıklarla). Host bu arada kaydı durdurduysa, yeniden bağlanınca konuğun kaydı da durur.

**Nasıl çalışıyor:**

- **Ağ:** QUIC (quinn). Her oda kendi kendine imzalı bir sertifika üretir; sertifikanın SHA-256 parmak izi ve gizli bir anahtar davet bağlantısındadır. Konuk yalnızca o sertifikaya bağlanır, anahtarı bilmeyen içeri giremez.
- **Canlı ses:** Opus, 48 kHz mono, 20 ms paketler (yaklaşık 48 kbit/s), QUIC datagramlarıyla. Yankı engelleme macOS'un ses işlemesiyle (voice processing). Host paketleri karıştırmadan diğer katılımcılara iletir; her alıcı gönderen başına 60 ms'lik bir titreşim (jitter) tamponu tutar.
- **Senkron verisi:** Konuk ile host saat farkını ping/pong ile ölçer (en düşük gidiş-dönüş süreli örnek). Konuğun `session.json` dosyasına bir `remote` bölümü yazılır:

```json
"remote": {
  "room_id": "3f9c…",
  "participant_id": 1,
  "host_start_ns": 81234567890123,
  "clock_offset_ns": -1532000,
  "clock_rtt_ns": 2100000
}
```

[Birleştirme](#birleştirme) konuk kayıtlarını bu değerlerle host'un zaman çizgisine yerleştirir.

- **Canlı ses aygıtı:** Görüşme sistemin varsayılan giriş ve çıkışını kullanır. Stüdyoda seçilen aygıt yalnızca yerel kayda uygulanır.

### Aktarım

Konuğun kaydı, kayıt sürerken parça parça host'a gönderilir; host kaydı durdurduğunda geriye çoğunlukla yalnızca son birkaç saniye kalır.

```
~/Music/Podcasto/2026-12-05 19.30 Bölüm 9/      host'un oturumu
  track-01-sen.wav
  session.json
  konuklar/
    01 Deniz/                                   konuğun dosyaları, aynen
      track-01-deniz.wav
      session.json                              remote bölümüyle (saat farkı)
```

- **Doğrulama:** Konuk kaydı bitince her dosyanın son uzunluğu ve SHA-256 özeti gönderilir. `session.json` en son, bütün izler doğrulandıktan sonra gider; host, manifestin saydığı her iz gelmeden konuğu teslim alınmış saymaz. Host dosyayı `.part` olarak yazar, özeti karşılaştırır ve yalnızca eşleşirse asıl adını verir. Panelde **Teslim alındı ✓** ancak bundan sonra görünür. Özet tutmazsa dosya baştan gönderilir.
- **Kopma:** Bağlantı koparsa konuk yeniden bağlanınca host'a ne kadarının ulaştığını sorar ve oradan devam eder.
- **Canlı görüşme önce gelir:** Kayıt sürerken gönderim, dosyaların büyüme hızının iki katıyla sınırlıdır (en az 64 KiB/s); bir kopmadan sonra biriken kısım böylece görüşmeyi boğmadan yetişir. Aynı anda en çok iki parça yolda olur; host bir parçayı 60 saniyede alamazsa yalnızca o parça yeniden gönderilir, görüşme kopmaz. Kayıt bitince gönderim bağlantının izin verdiği hızla sürer.
- **Host'un diski:** Boş alan 2 GiB'in altına inerse aktarım bekler ("Host'un diskinde yer kalmadı"), host'un kendi kaydı etkilenmez. Yer açılınca kendiliğinden devam eder.
- **Güvenlik:** Yalnızca kabul edilmiş konuklar, yalnızca host'un başlattığı kayıtlar için ve yalnızca `track-NN-ad.wav` ve `session.json` adlı dosyalar gönderebilir. Konuk klasörünün yerini host belirler. Konuk başına bir kayıtta en çok 64 dosya, dosya başına en çok 4 GiB.
- **Erken ayrılma:** Gönderim bitmeden **Ayrıl**, **Odayı kapat** ya da uygulamadan çıkış onay ister. Yarım kalan kayıt konuğun Mac'inde durur; konuk klasörünü (Finder'da göster) host'a başka bir yolla gönderebilir.

## Birleştirme

Her Mac kendi ses kartının saatiyle kaydeder: dosyalar aynı anda başlamaz ve aynı hızda ilerlemez. İki ses kartı arasında birkaç on ppm fark olabilir; bu, bir saatte 100 ms'yi aşar. Kayıt bitince stüdyodaki **Birleştir** düğmesi (ya da `podcasto merge`) her izi host'un zaman çizgisine yerleştirir ve bir teslim paketi yazar. Asıl kayıtlar değişmez.

```
2026-12-05 19.30 Bölüm 9/
  teslim/
    01 Sen.wav               host'un izi, olduğu gibi
    02 Deniz.wav             konuğun izi, hizalanmış ve drift'i düzeltilmiş
    karisim.wav              tüm izlerin toplamı, -16 LUFS / -1 dBTP hedefiyle
    isaretler.txt            host'un işaretleri (Audacity etiket biçimi)
    birlestirme.json         her iz için kayma, drift, güven, boşluklar
```

**Nasıl hizalanıyor:**
- **Zaman işaretleri:** Kayıt sırasında motor saniyede bir "bu kare şu anda yakalandı" bilgisini `session.json`'a yazar (`timing`). Uzun kayıtlarda liste seyreltilir, en çok 600 nokta kalır.
- **Saat farkı:** Konuk, host'la ölçtüğü saat farkını her değiştiğinde yazar (`remote.clock_log`, en çok 300 örnek).
- **Hesap:** Bu üç doğru (host'un ses kartı, konuğun ses kartı, iki Mac'in saat farkı) birleşince her konuk izi için bir başlangıç kayması ve bir hız oranı çıkar. İz 32 dokunuşlu pencereli sinc ile host'un zaman çizgisine yeniden örneklenir. Host'un kendi izleri örneği örneğine kopyalanır.
- **Eşit uzunluk:** Bütün izler host'un ilk karesinde başlar ve host'un kaydı kadar sürer. Konuk erken başladıysa baştan kırpılır, geç başladıysa önüne sessizlik eklenir.

**Güven:** Stüdyoda her konuk için bir satır görünür: "Deniz +41 ms · drift 0,8 ppm · yüksek güven".

| Güven | Ne zaman | Ne yapmalı |
|---|---|---|
| yüksek | En az 3 saat örneği ve belirsizlik ≤ 10 ms | Hiçbir şey |
| orta | Saat verisi var ama az ya da bağlantı yavaştı; satırda ±ms yazar | Montajda kulakla kontrol |
| düşük | Konuk kayıt boyunca hiç bağlanamadı; iki Mac'in duvar saatine göre yerleştirildi | Montajda elle kaydırın |

Belirsizlik, en iyi gidiş-dönüş süresinin yarısı ile zaman işaretlerinin doğrudan en büyük sapmasının toplamıdır. CoreAudio'nun bildirmediği cihaz gecikmesi (ör. Bluetooth mikrofon) bu sayıya girmez.

**Karışım:** `karisim.wav` tüm izlerin toplamıdır. Kazanç, hedef ses yüksekliğine (varsayılan -16 LUFS) ve tepe sınırına (-1 dBTP) göre ayarlanır, ikisinden düşük olan seçilir. Sınırlayıcı (limiter) yoktur; tepe sınırı kazancı belirlediyse rapor bunu söyler. Hedefler Ayarlar'dan değişir.

**Eksikler:** Dosyaları henüz gelmeyen ya da kaydı düzgün kapanmamış konuklar pakete girmez ve satır olarak listelenir. Birleştir yine çalışır; dosyalar gelince yeniden birleştirmek eski paketin yerine yenisini yazar.

**Zaman çizgisi:** Paket ayrıca `proje.fcpxml` içerir (FCPXML 1.10, Final Cut Pro ve DaVinci Resolve için). Hizalanmış WAV'lar ve herkesin görüntü parçaları kendi şeritlerinde, kare ızgarasına oturmuş zamanlarla yer alır. Görüntü dosyaları kopyalanmaz, yerinden başvurulur; oturum klasörünü taşırsanız proje dosyası onları bulamaz.

## Video

Her Mac kendi kamerasını yerelde kaydeder; görüntü canlı görüşmede taşınmaz, kayıt asla ağa bağlı değildir.

**Kalite:** Ayarlar'dan seçilir: `4K` (3840×2160, yaklaşık 30 Mbit/s, kişi başı saatte ~13,5 GB), `1080p` (yaklaşık 10 Mbit/s, ~4,5 GB) ya da `Kapalı` (varsayılan). Kamera bu kaliteyi veremiyorsa altındaki en iyi biçim kullanılır. Kare hızı 30 fps'e kilitlenir (kamera vermiyorsa en yakını). Mac donanımda HEVC kodlayabiliyorsa HEVC, değilse H.264. Kalan disk süresi görüntüyü de hesaba katar. Host konuklar için bir üst sınır da belirler (varsayılan 1080p); konuk daha düşüğünü seçebilir.

**Konuğun ayrı onayı:** Bekleme odasında ikinci bir kutu vardır, varsayılan olarak boştur: "Görüntüm de bu cihazda kaydedilsin ve host'a gönderilsin." İşaretlenmeden kamera hiç açılmaz, önizleme de dahil. Host bunu açamaz. Konuk kayıt sırasında **Görüntü kaydını durdur** diyebilir: o anki parça hemen kapanır, sonra o ana kadarki görüntü için **Sakla** ya da **Sil** sorulur. Silinen parçalar konuğun Mac'inden silinir ve gönderilmez. Host listede "Görüntü: kapattı 00:23:10" görür.

**Görüntü sesi asla durdurmaz:** Kamera çıkarılırsa, kodlayıcı ya da disk hatası olursa yalnızca görüntü durur ve nedeni gösterilir; ses kaydı sürer.

**Dosyalar:**
```
2026-12-05 19.30 Bölüm 9/
  video-01-000.mov      5 dakikalık parçalar, tamamlanınca yeniden adlandırılır
  video-01-001.mov
  video.json            kamera, boyut, fps, kodek, durum; her parça için ilk ve son
                        karenin yakalanma zamanı (ses işaretleriyle aynı saat), kare ve
                        düşen kare sayısı
```
Parça gizli bir adla yazılır ve tamamlanınca adlandırılır; çökme en çok açık olan parçayı kaybettirir. Görüntü sözü verilen bir kayıtta kamera hiç açılamazsa da `video.json` yazılır, nedeniyle.

**Aktarım sırası:** Önce sesler, sonra `session.json`, sonra görüntü parçaları, en son `video.json`. Görüntü yalnızca o Mac'te kayıt yokken gönderilir; bir sonraki kaydın canlı görüşmesiyle yarışmaz. Host önce "Ses teslim alındı ✓ · görüntü geliyor", görüntü de bitince "Teslim alındı ✓" gösterir. Birleştirme ses gelmişse uyarmaz, görüntü sonra gelirse yeniden birleştirilebilir. Ev bağlantısında saatlerce sürebilir; uygulama kapanırsa yarım kalan gönderim kaldığı yerden devam etmez (ayrılırken uyarılır).

**Birleştirmede:** Her parçanın ilk karesi, o kişinin kendi ses zaman çizgisine, oradan sesin hizalamasıyla host'un zaman çizgisine çevrilir. Dudak senkronu yalnızca o kişinin Mac'ine bağlıdır. Rapor kişi başına görüntüyü listeler; söz verilip gelmeyen, durmuş ya da geri çekilmiş görüntü sorun satırı olarak yazılır.

## Aynı oda, birden çok kamera

İki ya da daha çok kişi aynı odada, tek ses kartıyla kaydettiğinde bütün mikrofonlar ses kartının tek saatiyle örneklenir; ses hizalaması gerekmez. Kameralar host'un Mac'ine bağlanır: her kişiye bir yakın kamera, isteğe bağlı bir genel plan.

**Stüdyo düzeni** (stüdyo başlığındaki düğme, kayıt dışındayken):
- Her giriş kanalı bir kişidir (kanal etiketi kişinin adıdır). Her kişi için yakın kamera seçilir ya da "Yok" bırakılır. İki kişi aynı kamerayı paylaşabilir (ikili çekim).
- "Görüntü kaydına izin veriyor" kutusu: izin vermeyen kişinin yakın kamerası hiç açılmaz. Bu kamera başka birinin de yakın kamerasıysa (ikili çekim) o da kaydedilmez ve düzen bunu söyler. Genel plan onu da çekiyorsa uyarılır ("Deniz görüntü kaydına izin vermedi, Kamera C onu da çekiyor."); "Genel planı kaydet" kapatılabilir.
- Her kamera için gecikme (ms): HDMI üzerinden gelen görüntü sesten geç kalır; birleştirme bu kadar öne alır.
- Yük tahmini: "3 kamera · 4K · saatte ~41 GB". 4K'da 2'den fazla kamerada USB ve kodlama kapasitesi uyarısı.
- Düzen saklanır; bir sonraki açılışta aynıdır. Düzende kamera varsa Ayarlar'daki tek kamera seçimi hiç kullanılmaz, düzenin kameralarından hiçbiri kaydedilemese bile.

**Kayıt:** Her kamera kendi dosyalarına yazar: `video.json` / `video-01-…` (1. kamera), `video-02.json` / `video-02-…` (2. kamera) ve devamı. Kayıt başında `duzen.json` yazılır. Düzende seçili ama bağlı olmayan kameranın yerine başka kamera açılmaz; onun `video-NN.json` dosyası "Kamera bağlı değil." der. Bir kamera açılamaz ya da koparsa yalnızca o durur; diğerleri ve ses sürer. Stüdyo, kayıt sırasında ve kayıttan sonra hangisinin neden durduğunu yazar.

**Birleştirmede:** Her kamera ayrı bir şeritte ("Deniz · yakın", "Genel plan"). En az iki kamera şeridi varsa (uzak konukların kameraları dahil) otomatik bir kurgu da önerilir:

| Durum | Plan |
|---|---|
| Biri en az 0,8 sn konuşuyor | O kişinin yakın kamerası |
| İki kişi 1 sn'den uzun aynı anda konuşuyor | Genel plan |
| 2 sn sessizlik | Genel plan |
| 0,8 sn'den kısa sesler ("hı hı", gülme) | Plan değişmez |
| En kısa plan | 2,5 sn |
| Genel plan yok | Son konuşanda kalır |
| Kameranın o anda görüntüsü yok (koptu, geç başladı) | O kamera seçilmez; genel plan ya da görüntüsü olan bir kamera |

Konuşma, her kişinin hizalanmış izinden 50 ms'lik pencerelerle bulunur. Bir pencere, izin kendi gürültü tabanının 12 dB üstündeyse, -50 dBFS'i aşıyorsa ve o anda en yüksek izin 10 dB yakınındaysa konuşmadır. Böylece sabit uğultu ve öteki konuşanın bu mikrofona sızan sesi konuşma sayılmaz. Uzak konuklar kendi kameralarıyla kurguya girer. Kurgu `proje.fcpxml`'de ikinci bir proje ("Program (otomatik)", altında `karisim.wav`) ve `gecisler.txt` (zaman ve kamera listesi) olarak yazılır. Birleştirme panelinde "Otomatik kurgu: 37 geçiş" satırı görünür.

## Hızlı başlangıç (CLI)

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

### `podcasto merge <KLASÖR>`

Host'un oturum klasöründeki kaydı ve `konuklar/` altındaki konuk dosyalarını hizalar, `teslim/` klasörünü yazar (bkz. [Birleştirme](#birleştirme)).

```
podcasto merge "~/Music/Podcasto/2026-12-05 19.30 Bölüm 9" --lufs -16 --true-peak -1
01 Sen.wav: Sen  offset +0.0 ms, drift +0.0 ppm, Yuksek (±0.0 ms)
02 Deniz.wav: Deniz  offset +41.2 ms, drift +0.8 ppm, Yuksek (±1.4 ms)
karisim.wav: -16.0 LUFS, -3.2 dBTP (gain +4.1 dB)
```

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
  src/disk.rs                 boş disk alanı, kalan kayıt süresi
  src/sessions.rs             oturum klasörü adları, oturum taraması
crates/room/                  uzak katılım: QUIC oda (host) ve bağlantı (konuk)
  src/proto.rs                denetim mesajları, ses datagramları
  src/invite.rs               davet bağlantısı
  src/clock.rs                saat farkı tahmini
  src/tls.rs                  oda sertifikası, parmak iziyle sabitleme
  src/host.rs                 RoomHost: kabul, iletme, kayıt komutları
  src/guest.rs                RoomGuest: bağlantı, yeniden bağlanma
  src/net.rs                  bu Mac'in ağ adresleri
  src/transfer.rs             aktarım: dosya adı kuralları, Inbox (host), Outbox (konuk)
  src/host_upload.rs          host: kayıt klasörleri, konuk başına gelen kutusu
  src/guest_upload.rs         konuk: gönderim döngüsü, hız sınırı
crates/merge/                 birleştirme: hizalama, drift düzeltme, teslim paketi
  src/fit.rs                  en küçük kareler doğrusu
  src/align.rs                konuk izinin host zaman çizgisindeki yeri ve güveni
  src/resample.rs             pencereli sinc ile yeniden örnekleme
  src/loudness.rs             EBU R128 ses yüksekliği ve gerçek tepe (ebur128)
  src/package.rs              teslim/ klasörü, rapor
  src/video.rs                görüntü parçalarının zaman çizgisindeki yeri
  src/fcpxml.rs               proje.fcpxml (Final Cut Pro / DaVinci Resolve)
  src/layout.rs               duzen.json: kişiler, kameralar, gecikmeler
  src/program.rs              konuşma algılama ve otomatik kurgu
crates/podcasto-ffi/          uygulama için C arayüzü (JSON), include/podcasto.h
  src/room.rs                 oda tutamaçları, konuğun komutla başlayan yerel kaydı
apps/podcasto-mac/            Podcasto.app (SwiftPM, macOS 14+)
  Sources/CPodcasto/          C modülü: başlık dosyası, Rust kütüphanesine bağlantı
  Sources/PodcastoKit/        FFI sarmalayıcı, modeller, StudioModel, seviye göstergesi,
                              RoomModel / JoinModel, canlı ses (Opus, jitter tamponu),
                              kamera (VideoCapture, SegmentWriter, video.json),
                              stüdyo düzeni (StudioLayout)
  Sources/Podcasto/           SwiftUI pencereleri
  Resources/Info.plist        uygulama Info.plist'i
apps/podcasto-cli/            `podcasto` komut satırı aracı
  build.rs                    ikili dosyaya gömülen Info.plist
  tests/cli.rs                gerçek ikili dosyayla testler (SIGKILL/SIGTERM dahil)
assets/icon/                  ikon: podcasto.svg (ana çizim), AppIcon.icns, PNG
packaging/                    imza entitlement'ları
scripts/build-ffi.sh          Rust kütüphanesi (libpodcasto_ffi.a), --universal
scripts/bundle-app.sh         dist/Podcasto.app: derleme, montaj, imza
scripts/release.sh            imzalı ve notarized universal DMG
claudedocs/ux-tasarim.html    UX tasarımı: akışlar, durum makinesi, edge case'ler
docs/superpowers/plans/       uygulama planı
```

## İmzalı sürüm üretmek

[`scripts/release.sh`](scripts/release.sh) şu adımları sırayla yapar:

1. **Derleme ve montaj** ([`scripts/bundle-app.sh`](scripts/bundle-app.sh)): Rust kütüphanesi, uygulama ve CLI `arm64` ve `x86_64` için derlenip universal dosyalarda birleştirilir. `Podcasto.app` oluşturulur; CLI `Contents/Helpers/podcasto` konumuna konur.
2. **İmza:** Önce CLI, sonra uygulama Developer ID ile imzalanır: hardened runtime, güvenli zaman damgası ve mikrofon izni ([`packaging/podcasto.entitlements`](packaging/podcasto.entitlements)). Hardened runtime bu izin olmadan mikrofon sesini engeller.
3. **Kontrol:** Team ID'si olmayan ya da mikrofon iznini taşımayan bir paket yayınlanmaz.
4. **Uygulama onayı:** Uygulama Apple'a onaya gönderilir (`notarytool`) ve onay damgası uygulamaya işlenir (`stapler`).
5. **DMG:** `Podcasto.app`, `Applications` kısayolu ve Podcasto birim ikonuyla DMG oluşturulur, imzalanır, onaya gönderilir ve damgalanır.
6. **Doğrulama:** Gatekeeper değerlendirmesi çalışır ve SHA-256 özeti yazılır.
7. **Güncelleme beslemesi:** Sparkle'ın `generate_appcast` aracı DMG'yi Keychain'deki `podcasto` EdDSA anahtarıyla imzalar ve `dist/appcast.xml` dosyasını yazar. Anahtar bir kez `generate_keys --account podcasto` ile oluşturulur; açık anahtarı `Info.plist`'teki `SUPublicEDKey`'dir.

Yüklü uygulamalar `releases/latest/download/appcast.xml` adresini okur. Bu yüzden `appcast.xml` GitHub sürümüne DMG ile birlikte eklenmeli ve sürüm **ön sürüm olarak değil** normal sürüm olarak yayınlanmalıdır; GitHub'ın "son sürüm" adresi ön sürümleri atlar.

```sh
DEVELOPER_ID="Developer ID Application: Ad Soyad (TEAMID)" \
NOTARY_PROFILE=<xcrun notarytool store-credentials ile kaydettiğiniz profil> \
scripts/release.sh
# Çıktı: dist/Podcasto-<sürüm>.dmg, .sha256 ve dist/appcast.xml
```

Bunun için bir Apple Developer Program üyeliği, Keychain'de "Developer ID Application" sertifikası ve bir notarytool profili gerekir.

Uygulamanın paket kimliği `com.alperenkisi.podcasto`'dur. CLI'ın ikili dosyasına ayrıca bir `Info.plist` gömülür ([`apps/podcasto-cli/build.rs`](apps/podcasto-cli/build.rs)); bu dosya `com.alperenkisi.podcasto.cli` kimliğini ve mikrofon kullanım açıklamasını taşır, böylece CLI uygulamanın dışında da çalışır.

## Geliştirme

```sh
cargo test                                   # tüm testler
cargo +1.89.0 test --locked                  # minimum Rust sürümünde
cargo clippy --all-targets -- -D warnings    # uyarı kalmamalı
cargo fmt --check

scripts/build-ffi.sh                         # uygulama testlerinden önce
(cd apps/podcasto-mac && swift test)         # Swift testleri (gerçek Rust kütüphanesiyle dahil)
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
- **Uyku:** Kayıt sırasında boşta uyku engellenir, ama kapağı kapatmak Mac'i yine uyutur.
- **Disk alanı:** Uygulama kalan süreyi gösterir ve 30 dakikanın altında uyarır, ama disk dolmadan kaydı durdurmaz; disk dolarsa kayıt bir yazma hatasıyla durur.
- **Uygulama dili:** Arayüz Türkçe, ama kayıt motorunun hata mesajları İngilizce.
- **Uygulama arayüz testleri:** Görünüm katmanı otomatik test edilmiyor; mantık `StudioModel` testleriyle kapsanıyor.
- **Şifreleme:** Kayıtlar diskte şifrelenmiyor.
- **Zaman damgası hassasiyeti:** `first_callback_host_ns`, ilk callback'in çalıştığı andır. Birleştirme bunun yerine cpal'in yakalama zamanından türetilen `timing` işaretlerini kullanır; CoreAudio'nun bildirmediği cihaz gecikmesi bu işaretlere de girmez. Gerçek iki Mac arasındaki hizalama hatası ölçülmedi; testler sentetik verilerle yapıldı.
- **İnce hizalama yok:** Birleştirme yalnızca saat verisine dayanır. Konuğun sesiyle host'taki canlı kopyası arasında çapraz korelasyon yapılmaz, çünkü host canlı kopyayı kaydetmiyor. Saat verisi olmayan konuk "düşük güven" ile işaretlenir.
- **Canlı kopya yedeği yok:** Dosyaları hiç gelmeyen bir konuğun yerine canlı görüşme sesi kullanılamaz.
- **Örnekleme hızı:** 48 kHz'de açılan cihazın sistem genelindeki ayarının değişip değişmediği doğrulanmadı.
- **İzin reddi yolu:** Mikrofon izni *reddedilmiş* durumdaki engelleme yalnızca birim testleriyle doğrulandı, gerçek sistemde denenmedi.
- **Dosya kilidi:** Kilit yalnızca `repair`'e karşı korur. Başka programlar kayıt sürerken dosyalara yazabilir.
- **Uzak katılım ağı:** NAT geçişi ve aracı sunucu yok. Konuk host'un UDP portuna doğrudan bağlanır: aynı ağda, Tailscale gibi bir VPN üzerinden ya da yönlendirilmiş bir portla. macOS güvenlik duvarı ilk odada gelen bağlantılara izin isteyebilir.
- **Canlı ses:** Görüşme sistemin varsayılan aygıtlarını kullanır; ses kartıyla kayıt yapan bir host, görüşme için de o kartı Sistem Ayarları'nda varsayılan yapmalıdır. Canlı ses motoru otomatik test edilmiyor (codec, tampon ve karıştırma test ediliyor); uçtan uca ağ akışı Rust testleriyle doğrulanıyor.
- **Konuk işaretleri:** Host'un işaretleri konuk kaydına eklendiği anda yazılır; sonradan yazılan not konuğa gitmez.
- **Video:** Görüşmede canlı görüntü yok; konuk yalnızca kendi önizlemesini, host konuğun görüntü durumunu görür. Kamera yakalama (AVCaptureSession, biçim seçimi, kare hızı kilidi) otomatik test edilmiyor, çünkü testte kamera açmak izin ister ya da takılır; parça yazıcı sentetik karelerle test ediliyor. Gerçek kamerayla uzun kayıt ve parça sınırlarında kare kaybı denenmedi. `proje.fcpxml` yalnızca yapısal olarak (XML, kare ızgarası, URL'ler) doğrulandı; Final Cut Pro ya da DaVinci Resolve'a aktarılarak denenmedi. 29,97 fps kameralar 30 fps ızgaraya yerleşir, kurgu programı uyarlar.
- **Aynı oda:** Canlı program görüntüsü ve kayıt sırasında elle geçiş yok; kurgu kayıttan sonra hesaplanır. Kamera gecikmesi elle girilir (senkron testi yok). Kameranın HDMI üzerinden gelen kendi sesi kaydedilmez. Mikrofonlar arası sızma azaltılmaz: izler ham kalır, karışımda sızma işlenmez. Konuşma algılama sızmayı en yüksek ize göre ayırır; iki kişi aynı yükseklikte konuşurken ve çok sızan odalarda yanılabilir (yakın, dinamik mikrofon önerilir). Odadaki mikrofonlar uzak konuğa gitmez; canlı görüşme sistemin varsayılan girişini kullanır. Birden çok kameranın aynı anda kaydı ve USB yükü gerçek kameralarla denenmedi; otomatik kurgu sentetik seslerle test edildi.
- **Kayıtlar arasında görüntü aktarımı:** Görüntü yalnızca kayıt yokken gönderilir, ama o sırada hız sınırı yoktur; kayıtlar arasındaki canlı görüşme yavaş bir bağlantıda bundan etkilenebilir. Konuk görüntüsü gelmeden ayrılırsa host'ta "görüntü gelmedi" yazar; ses birleştirmeye girer.
- **Aktarımın sürdürülmesi:** Uygulama yeniden açıldığında ya da oda kapandığında yarım kalan aktarım devam etmez; dosyalar konuğun Mac'inde kalır ve elle gönderilir.

## Yol haritası

Tasarım, akışlar ve edge case'ler [`claudedocs/ux-tasarim.html`](claudedocs/ux-tasarim.html) dosyasında. Bu depodaki kayıt çekirdeği ilk adım. Sıradaki büyük parçalar:

1. **Uzak katılım (native uygulama):** Sesli katılım hazır, bkz. [Uzak katılım](#uzak-katılım).
2. **Video ve ayrı onay:** Yerel 4K/1080p kayıt, konuğun ayrı görüntü onayı ve FCPXML hazır, bkz. [Video](#video). Görüşmede canlı görüntü sonraki sürümde.
3. **Host denetimleri:**
   - Herkesi sustur; kayıttan veya kurgudan çıkar.
   - Kamera kapat; talkback, solo, işaret koyma.
4. **Arka planda aktarım:** Hazır, bkz. [Aktarım](#aktarım).
5. **Birleştirme:** Saat senkronu ve drift düzeltmesiyle hizalama ve teslim paketi hazır, bkz. [Birleştirme](#birleştirme). Canlı kopya ile çapraz korelasyon ve "canlı kopyayla tamamla" sonraki sürümde.
6. **Aynı oda kurulumları:** Stüdyo düzeni, birden çok kamera ve konuşana göre otomatik kurgu hazır, bkz. [Aynı oda](#aynı-oda-birden-çok-kamera). Canlı program görüntüsü, otomatik senkron testi ve sızma azaltma sonraki sürümde.
7. **Masaüstü arayüzü:** Host stüdyosu, konuk paneli ve konuğun bekleme odası hazır (Podcasto.app).

## Katkı

Hata bildirimleri ve pull request'ler memnuniyetle karşılanır. Göndermeden önce şunların hepsi temiz geçmeli:

```sh
cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check
scripts/build-ffi.sh && (cd apps/podcasto-mac && swift test)
```

Kod Rust 1.89 ile derlenmeye devam etmeli. Daha yeni bir dil veya kütüphane özelliği gerekiyorsa `rust-version`'ı ve bu README'yi birlikte güncelleyin.

## Lisans

İki lisanstan birini seçerek kullanabilirsiniz:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

Aksi açıkça belirtilmedikçe, bu projeye dahil edilmek üzere gönderdiğiniz her katkı, Apache-2.0 lisansında tanımlandığı şekliyle, ek koşul olmadan yukarıdaki iki lisansla lisanslanmış sayılır.
