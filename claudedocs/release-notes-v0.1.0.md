İlk sürüm: macOS için yerel, çok kanallı kayıt çekirdeği ve `podcasto` komut satırı aracı.

> **Ön sürüm.** Yerel ses kaydı çalışıyor ve gerçek mikrofonla doğrulandı. Bu imzalı paketin gerçek mikrofonla kaydı (hardened runtime + mikrofon izni) henüz denenmedi. Uzak katılım, video ve birleştirme henüz yok.

## İndir

`Podcasto-0.1.0.dmg`. Tek bir universal dosya, Apple silicon ve Intel Mac'lerde çalışır. Developer ID ile imzalı ve Apple tarafından onaylanmış (notarized), Gatekeeper uyarısı vermez. Derleme hedefi macOS 11, ama yalnızca geliştirme Mac'inde denendi.

```sh
# DMG'yi açın, sonra:
sudo mkdir -p /usr/local/bin
sudo cp /Volumes/Podcasto-0.1.0/podcasto /usr/local/bin/
podcasto --version
```

İndirmenin bozulmadığını kontrol etmek için: `shasum -a 256 -c Podcasto-0.1.0.dmg.sha256`

## Neler var

- **`podcasto devices`:** Ses girişlerini, kanal sayılarını ve örnekleme hızlarını listeler.
- **`podcasto record`:** Her giriş kanalını ayrı bir 48 kHz / 24-bit WAV dosyasına kaydeder, yanına `session.json` yazar. Seçenekler: `--device`, `--labels`, `--duration`, `--allow-silence`, `--synthetic`.
- **`podcasto repair`:** Çökme veya `kill -9` sonrasında diske ulaşmış tüm sesi geri kazanır ve izleri aynı uzunlukta bitirir.
- **Kayıt güvenliği:**
  - Başlıklar ve oturum bilgisi saniyede bir diske yazılır.
  - `Ctrl-C`, SIGTERM veya SIGHUP kaydı düzgün kapatır. İkinci `Ctrl-C` beklemeden çıkar.
- **Zaman çizgisi korunur:** Kaybolan karelerin yerine sessizlik yazılır, kaybın yeri `session.json`'a kaydedilir. Ses kartı kesintileri sayılır.
- **Sessiz kayda karşı koruma:** Mikrofon izni reddedilmişse kayıt başlamaz. 3 saniye boyunca yalnızca dijital sessizlik gelirse kayıt durur ve izin ayarının yeri gösterilir.
- **4 GiB WAV sınırı (~8 sa 17 dk):** Dosyayı bozmadan kaydı temiz biçimde durdurur.
- **Türkçe etiketler:** Dosya adlarında Latin karşılıklarına çevrilir (`Çağrı` → `track-01-cagri.wav`).

## Bilinen sınırlar

- Ses verisi her checkpoint'te diske zorlanmaz (`fsync` yok). Elektrik kesintisinde işletim sisteminin henüz yazmadığı kısım kaybolabilir.
- Kayıt sırasında uyku engellenmez, disk alanı önceden kontrol edilmez.
- Mikrofon izni *reddedilmiş* durumdaki engelleme yalnızca birim testleriyle doğrulandı.

Ayrıntılar: [README](https://github.com/albooren/podcasto#readme)
