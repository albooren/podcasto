/*
 * Podcasto recorder C API.
 *
 * Structured values are UTF-8 JSON strings. Every returned string is owned by the caller
 * and must be released with podcasto_string_free(). Failures are {"error": "<message>"}.
 */
#ifndef PODCASTO_H
#define PODCASTO_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* An active recording. Freed by podcasto_stop(). */
typedef struct PodcastoRecorder PodcastoRecorder;

/* {"devices":[{"name","is_default","max_channels","sample_rates","unavailable"}]} */
char *podcasto_devices(void);

/*
 * config_json: {"out_dir", "title"?, "device"?, "synthetic"?, "labels"?, "allow_silence"?,
 *   "video"? (true: video.json will follow this take)}
 * Returns a handle and writes {"dir","channels","device"} to *out_json, or returns NULL
 * and writes {"error"}. out_json may be NULL.
 */
PodcastoRecorder *podcasto_start(const char *config_json, char **out_json);

/* {"running","timeline_frames","frames_written","dropped_frames","xruns","gaps",
 *  "levels":[…],"failure","disk_free_bytes","disk_seconds_left"}. Resets the meters. */
char *podcasto_status(PodcastoRecorder *recorder);

/* {"index","at_frame","label"} */
char *podcasto_add_marker(PodcastoRecorder *recorder, const char *label);

/* {} or {"error"} */
char *podcasto_set_marker_label(PodcastoRecorder *recorder, size_t index, const char *label);

/* Stops, finalizes and frees the handle (also on error). Returns the session summary. */
char *podcasto_stop(PodcastoRecorder *recorder);

/* {"dir"}: an unused folder under root named "<yyyy-MM-dd HH.mm> <title>". Not created. */
char *podcasto_session_dir(const char *root, const char *title);

/* {"sessions":[{"dir","title","state","frames_written","started_at_unix_ms"}]} newest first */
char *podcasto_scan_sessions(const char *root);

/* {"tracks":[{"file","header_frames","recovered_frames","changed","trimmed_to","error"}],
 *  "frames","state","failures"} */
char *podcasto_repair(const char *dir);

/* {"dir","lufs"?,"true_peak"?} -> {"dir","length_s","sources":[{"file","person","offset_ms",
 *  "drift_ppm","confidence","method","uncertainty_ms","gaps_s"}],"problems",
 *  "loudness":{"gain_db","limited_by_peak","lufs_after","true_peak_after_db"},
 *  "lufs_target","true_peak_target"} | {"error"}. Blocking: call off the main thread. */
char *podcasto_merge(const char *config_json);

void podcasto_string_free(char *s);

/* ---- Live rooms ---------------------------------------------------------------------- */

#include <stdint.h>

typedef struct PodcastoRoomHost PodcastoRoomHost;
typedef struct PodcastoRoomGuest PodcastoRoomGuest;

/* {"title", "port"?, "bind"?, "addrs"?, "min_free_bytes"?} -> handle; *out_json {"room_id","port","addrs","link"} */
PodcastoRoomHost *podcasto_room_host_start(const char *config_json, char **out_json);
/* {"cmd":"admit"|"reject"|"remove"|"mute","participant_id"} | {"cmd":"start_recording","session_id","dir"?,"video_max"?:"4k"|"1080p"|"off"}
 *   (guest files go to dir/konuklar/)
 * | {"cmd":"stop_recording"} | {"cmd":"marker","label"} | {"cmd":"invite","addrs":[…]} */
char *podcasto_room_host_command(PodcastoRoomHost *room, const char *cmd_json);
/* {"events":[{"type":"guest_waiting"|…|"guest_status" (with "video")|"guest_transfer"
 *   (state receiving|audio_done|done|refused)}], "participants":[…]} */
char *podcasto_room_host_events(PodcastoRoomHost *room);
void podcasto_room_host_send_audio(PodcastoRoomHost *room, uint32_t seq, const uint8_t *data, size_t len);
/* Packet length, -1 if none waiting, -2 if it did not fit in cap. */
int32_t podcasto_room_host_recv_audio(PodcastoRoomHost *room, uint8_t *buf, size_t cap, uint32_t *sender, uint32_t *seq);
void podcasto_room_host_close(PodcastoRoomHost *room);

/* {"addrs","room_id","title"} or {"error"} */
char *podcasto_invite_parse(const char *link);

/* {"link","name","sessions_root","device"?,"synthetic"?,"allow_silence"?} -> handle;
 * *out_json {"room_id","title","addrs"} */
PodcastoRoomGuest *podcasto_room_guest_join(const char *config_json, char **out_json);
/* {"cmd":"set_muted","muted"} | {"cmd":"stop_recording"} | {"cmd":"leave"}
 * | {"cmd":"set_video","enabled"} (consent; later takes promise video)
 * | {"cmd":"video_status","text"?} (shown to the host) */
char *podcasto_room_guest_command(PodcastoRoomGuest *room, const char *cmd_json);
/* {"events":[…],"recording":{"session_id","dir","status","video_max","video"}|null,
 *  "transfer":{…,"audio_done","video_acked_bytes","video_total_bytes"}|null,"pending","muted",
 *  "participant_id","clock"} */
char *podcasto_room_guest_events(PodcastoRoomGuest *room);
void podcasto_room_guest_send_audio(PodcastoRoomGuest *room, uint32_t seq, const uint8_t *data, size_t len);
int32_t podcasto_room_guest_recv_audio(PodcastoRoomGuest *room, uint8_t *buf, size_t cap, uint32_t *sender, uint32_t *seq);
/* Leaves, finalizes a running local recording, frees the handle. */
void podcasto_room_guest_close(PodcastoRoomGuest *room);

#ifdef __cplusplus
}
#endif

#endif /* PODCASTO_H */
