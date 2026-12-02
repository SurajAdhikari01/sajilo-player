# torrent

Core library behind Sajilo. No UI code lives here.

| Module          | Job                                                           |
|-----------------|---------------------------------------------------------------|
| `episode`       | Find playable videos in a torrent and order them by S/E number |
| `planner`       | Decide what to download ahead and what to delete (pure, tested) |
| `engine`        | librqbit session: add torrents, select files, stats            |
| `stream_server` | Local HTTP server with Range support that mpv streams from      |
| `player`        | Start and control mpv over its JSON IPC socket                  |
| `library`       | Shows, watch progress and settings, saved as JSON              |
| `controller`    | Async loop tying it together; publishes snapshots for the UI   |
