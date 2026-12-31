//! Core of Sajilo, a desktop player that streams video from torrents.
//!
//! - [`episode`] finds the episodes in a torrent and orders them.
//! - [`planner`] decides which episodes to download ahead and which to delete.
//! - [`engine`] wraps the librqbit torrent session.
//! - [`stream_server`] serves files over local HTTP while they download.
//! - [`player`] plays video through embedded libmpv.
//! - [`webseed`] reads HTTP mirrors (BEP 19) for torrents with no peers.
//! - [`title`] cleans release names into titles.
//! - [`metadata`] fetches optional posters and descriptions from TMDB.
//! - [`discovery`] finds titles on TMDB and in add-on catalogs.
//! - [`lab`] records prefetch experiments and summarises them.
//! - [`subtitles`] searches and downloads subtitles from OpenSubtitles.
//! - [`library`] saves shows, progress and settings.
//! - [`controller`] runs it all and publishes snapshots for the window.

pub mod addon;
pub mod anime;
pub mod audio;
pub mod calendar;
pub mod cast;
pub mod clip;
pub mod controller;
pub mod debrid;
pub mod deeplink;
pub mod device_sync;
pub mod discord;
pub mod discovery;
mod endpoint;
pub mod engine;
pub mod episode;
pub mod genres;
pub mod home;
pub mod indexer;
pub mod iptv;
pub mod lab;
pub mod library;
pub mod link_pin;
pub mod linked;
pub mod local;
pub mod mdblist;
pub mod mediaserver;
pub mod metadata;
pub mod notify;
pub mod outside;
pub mod plain;
pub mod planner;
pub mod player;
pub mod rar;
mod read_ahead;
pub mod remote;
pub mod review;
pub mod search;
pub mod skipdb;
pub mod sound_output;
pub mod stream_server;
pub mod streams;
pub mod stremio_import;
pub mod subsync;
pub mod subtitle_switch;
pub mod subtitles;
pub mod sync_bundle;
pub mod sync_merge;
pub mod title;
pub mod tools;
pub mod torznab_server;
pub mod trackers;
pub mod transcribe;
pub mod update;
pub mod usenet;
pub mod vpn;
pub mod webdav;
pub mod webseed;
pub mod words;
