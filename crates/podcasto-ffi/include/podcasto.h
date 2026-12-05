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
 * config_json: {"out_dir", "title"?, "device"?, "synthetic"?, "labels"?, "allow_silence"?}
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

void podcasto_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif /* PODCASTO_H */
