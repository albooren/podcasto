# Podcasto Same Room, Several Cameras (v1) — Design

Date: 2026-12-05 · Status: approved by the user's instruction "sırayla hepsini yap, soru sorma"
and "bu döngüyü devam ettir ve appi tamamla". Decisions not quoted from the user or from
`claudedocs/ux-tasarim.html` ("Oda kurulumu: tek ses kartı, birden çok kamera") are Claude's
calls and are marked (call).

## Intent

Sixth and last roadmap project. Two or more people sit in one room. They use one audio
interface (one clock, so the audio is in sync to the sample) and several cameras on the
host's Mac: one close-up per person and one wide shot. After the take, the merge places
every camera on the timeline and proposes a program cut. The cut follows who is speaking.
It is exported as an edit list next to the separate camera tracks (ISOs). Remote guests
still join as before (a mixed session).

## Goals

- **Stüdyo düzeni** (a sheet opened from the studio): for each input channel, the person
  (its label). For each person, their close camera (or none). One optional wide camera
  (genel plan). For each camera, a delay in ms (HDMI latency) that the merge subtracts.
  For each person, "Görüntü kaydına izin veriyor" (on by default for people in the room).
  The layout is saved and restored on the next launch (one saved layout (call)).
- **Several cameras at once:**
  - Every camera assigned in the layout records with the existing segment writer. Its own
    number goes in the file names: `video-02-000.mov`, with manifest `video-02.json`.
  - Camera 1 keeps `video.json`, so single-camera takes are unchanged.
  - The quality setting applies to every camera.
  - One camera failing never stops the others or the audio.
- **Consent:** a person who did not consent has no close camera recorded. If the wide
  camera is on, the layout shows the UX doc's warning: "Deniz görüntü kaydına izin vermedi,
  Kamera C onu da çekiyor." The choice is to record the wide shot anyway or not record it
  (the toggle "Genel planı kaydet").
- **Load warning:** the layout shows an estimate, "3 kamera · 4K · saatte ~40 GB". When
  more than 2 cameras record at 4K, it also says "USB bant genişliği ve kodlama kapasitesi
  sınırda olabilir".
- **`duzen.json`:** written in the session folder at take start. It records the people
  (name, track files, close camera index) and the cameras (index, name, role
  `close` / `wide`, person, `offset_ms`). The merge reads it. Without it, the host's video is
  one person's camera, as in project 5.
- **Merge:**
  - Reads every `video.json` and `video-NN.json` in a person's folder.
  - Subtracts each camera's `offset_ms`. One video lane per camera, labelled
    "Deniz · yakın" or "Genel plan".
  - Then the **program cut**:
    - Per-person speech activity comes from that person's aligned track: frames above a
      threshold relative to the track's own loudness (call). Remote guests count, with
      their camera.
    - Rules from the UX doc:
      - Speaker for ≥ 0.8 s → their close camera.
      - Two people speaking for > 1 s → wide shot.
      - Silence for 2 s → wide shot.
      - Speech under 0.8 s → ignored.
      - Shortest shot 2.5 s.
      - "40 s'de genel plana kes" stays off (default off; not built).
    - No wide camera: the cut stays on the last speaker's camera instead (call).
    - A person without a camera at that time: the wide shot, or no change if there is none.
  - The cut is written in `proje.fcpxml` as a second project, "Program (otomatik)": the
    chosen clips on the main storyline plus `karisim.wav`. It is also written as
    `gecisler.txt` (time, camera, person; readable).
  - The report gains a `program` summary: the number of cuts and the shots per camera.

## Non-goals

- A live program view and live switching (Manuel 1–4) during the take. The cut is computed
  after the take, from the real tracks (call: keeps recording independent of any live
  processing; the UX doc's "Geçişlerin kurgu listesi olarak dışa aktarılması" is what
  ships).
- An automatic sync test (clap or flash detection). The delay is entered by hand (call).
- Recording the camera's own HDMI audio as a backup track.
- Bleed reduction (auto-mixer) in the mix, and mix-minus of the room's mics to a remote
  guest.
- Several saved layout templates, and the "40 s" cut-to-wide rule.
- Several cameras on a guest's Mac.

## Anti-goals

- A camera failure or overload stops or damages the audio take.
- A close camera of someone who did not consent is recorded.
- The cut drops or reorders audio: the program uses `karisim.wav` unchanged.

## Approaches considered

1. **Cut at merge time from the aligned tracks (chosen).**
   - Nothing live can fail during the take.
   - The cut uses the final, aligned audio.
   - Cost: no program monitor during the take.
2. **Live switching in the studio, recorded as an event log.** It matches the UX doc's
   program view. It needs live activity detection and a program monitor. A wrong live cut
   would still need re-cutting, and the event log adds a failure path during the take.
3. **FCPXML multicam clip (`mc-clip`).** It is the editor-native form, but complex
   (angles, sync points). Without Final Cut on this Mac it cannot be verified. Lanes plus a
   flat program project are simpler and import as plain clips.

## Left to the builder

- Exact activity threshold and smoothing.
- The layout sheet's layout.
- The camera labels in lanes.
