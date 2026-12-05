# Podcasto "Konsol" Studio Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** The studio and join pages are rebuilt in direction D, "Konsol", for both the host (inviter) and the guest (joiner). Each person is a large strip with name, level meter and state. The invite and transfer state sit in the same view. The header shows only what that person can do.

**Spec:** The user approved the canvas "Podcasto ana ekran tasarımı" on 2026-12-06 ("güzel uygula"): https://claude.ai/artifact/Fs1WAwKiTf7q9FYsxLkSnT. The rows are "D · Davet eden (host)" (KonsolHostHazir, KonsolHostKayit) and "D · Davete katılan (konuk)" (KonsolKonukKatil, KonsolKonukKayit). Decisions not drawn there are Claude's calls, listed below.

## Global Constraints

- Swift builds warning-free.
- No TODOs or stubs.
- UI copy in Turkish.
- Colours come from `Theme`.
- Commits `<type>: <description>` + `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Recording, call and transfer behaviour does not change, except that a guest in a session can no longer start a host take.
- Nothing is drawn that has no data behind it. No invented numbers.

## Cut from the drawing (no data yet; not built, not faked)

- **Live video:** the CANLI tiles of the other side, and the "Görüntüm görüşmede canlı görünsün" consent row. These belong to the separate live-video project.
- **Latency:** the "18 ms" values.
- **Device names:** "MacBook Air" and similar.
- **Reachability:** "ulaşılabiliyor".
- **Headphones:** the "Kulaklık takılı" check.
- **Host transfer:** shown as bytes ("1,2 GB geldi"), not a percent; the host has no total.
- **Guest transfer:** one bar (the acked/total pair), plus "Ses gönderildi ✓" when `audioDone`. No separate audio and video bars.
- **Guest room list:** the host is one stream, so it is one strip titled "Stüdyo (host)". The people behind the host's channels are not knowable.

## Calls (not in the canvas)

- **The "Konuk davet et" page stays** for the address field and Uygula. The studio's invite card links to it.
- **Room closed:** the studio's right column shows a "Konuk davet et" card with "Odayı aç".
- **Everything the studio shows today stays:** recovery banner, take summary, merge panel, video-off panel, camera tiles (permission, "Kayda girmeyecek", hide), health, markers, error rows, echo-cancellation note.
- **Channel controls live in the strip:** the include checkbox and the name field. The device picker and rescan sit in the "Bu Mac" section title.
- **Layout:** strips are compact (about 64 pt) when there are more than 4 channels. The page scrolls. The window minimum stays 1000×600.
- **Guest in a call:** the self-view uses JoinModel's existing camera session, never a second open.
- **Join form:** the link field gets the initial focus.

## Review Focus

1. A guest in a session presses ⌘R or the "Kayıt" menu, or the header. No host take starts.
2. With 8 channels and 3 guests at 1000×600, nothing overlaps and the page scrolls.
3. The host's camera tiles still close when leaving the studio page, and the guest's camera is not opened twice.
4. A guest who is reconnecting, waiting for admission, or after the take sees a correct state with no stale meter.
5. Per-sender levels decay to zero when a sender stops sending.

---

### Task 1: Guest session blocks host takes

- `StudioModel.guestSessionActive: Bool`. While it is true, `start(now:)` does nothing.
- `MainView` sets it from `UpdatePolicy.isGuestSession(join.phase)`.
- The header shows the guest status pill ("Kayıt host'ta · 00:24:17" or "Görüşmede") with Sustur and Ayrıl, and no record button.
- [ ] RED: `testGuestSessionBlocksStart` (`engine.lastConfig == nil` after `start`).
- [ ] GREEN, then build.
- [ ] Commit `fix: a guest in a session cannot start a host take`.

### Task 2: Per-sender live levels and level history (PodcastoKit)

- `Playout.peaks() -> [UInt32: Float]`. It is the peak since the last call, per sender, under a lock. It is read on the 50 ms tick.
- `LiveAudio.takePeerPeaks()` forwards it.
- `RoomModel.guests[i].level: Float` and `JoinModel.peers: [Peer{id,name,level,muted,isHost}]`. `peers` is built from `.participants`, minus this guest's own id from `.connected`. The host is `HOST_ID` 0, named "Stüdyo (host)".
- `LevelHistory`: a fixed number of buckets (300 s / 1 s), one lane per name. `push(levels:at:)` and `lanes`. It is pure.
- [ ] RED:
  - `testPeaksArePerSenderAndReset`
  - `testPeersExcludeSelf`
  - `testHistoryKeepsLastFiveMinutes`
  - `testSilentSenderDecaysToZero`
- [ ] GREEN, then commit `feat: per-sender live levels and level history`.

### Task 3: Host studio page in Konsol style

- New `PersonStrip` view (avatar initial, name, sub line, tags, meter, dB, trailing buttons; regular and compact).
- `StudioPage`:
  - Left column: "Bu Mac" strips from the channels; "Konuklar" strips from `room.guests`:
    - waiting: Kabul et and Reddet
    - connected: Sustur and Çıkar
    - recording: state plus the bytes received
  - Left column, before the take: "Kayda hazır mı?" checklist.
  - Left column, during the take: the "Son 5 dakika" waveform with marker flags.
  - Right column:
    - invite card (open: link, Kopyala, Odayı kapat; closed: Odayı aç; in a take: one line)
    - camera tiles, markers, health
- Larger header (title 26 pt, timer 34 pt).
- [ ] Build warning-free; run the bundled app (synthetic channels) and look at it.
- [ ] Commit `feat: konsol studio page for the host`.

### Task 4: Guest join page in Konsol style

- `JoinView`:
  - Form: link field (initial focus), invite info row, name field, own strip with mic picker, consent rows, camera preview and quality, big Katıl.
  - Waiting / connecting / reconnecting state.
  - In call: own strip, "Odadakiler" peer strips, "Host'a gönderim" card, own camera tile, live-audio note.
- [ ] Build; run two instances (synthetic) and look at them.
- [ ] Commit `feat: konsol join page for the guest`; `docs: konsol studio`.
