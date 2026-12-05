//! Live TV page: browse, filter, probe, favorite, and play IPTV channels.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui,
    vec2,
};
use torrent::controller::{Command, Snapshot, TvChannelView};
use torrent::iptv::IptvSource;

use super::Action;
use super::icons::{self, Icon};
use super::player_view::{self, VideoFrame};
use super::theme::{
    self, ACCENT, BORDER, ERROR, GOOD, MARGIN, MUTED, SURFACE, SURFACE_HOVER, TEXT, WARN,
};

const CARD_MIN_WIDTH: f32 = 260.0;
const CARD_MAX_WIDTH: f32 = 380.0;
const CARD_HEIGHT: f32 = 96.0;
const GAP: f32 = 16.0;
const PROBE_LIMIT: usize = 48;

/// Which subset of channels is shown.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    All,
    Favorites,
    Recent,
}

impl Tab {
    const ALL: [(Self, &'static str); 3] = [
        (Self::All, "All"),
        (Self::Favorites, "Favorites"),
        (Self::Recent, "Recent"),
    ];
}

/// Ephemeral filter state persisted in egui temp memory.
#[derive(Clone, Default, PartialEq, Eq)]
struct FilterState {
    initialized: bool,
    query: String,
    tab: Tab,
    show_offline: bool,
    country: Option<String>,
    category: Option<String>,
}

#[derive(Clone, Default)]
struct TvCache {
    channel_count: usize,
    recent_len: usize,
    countries: Vec<(String, String)>,
    categories: Vec<String>,
    filter: FilterState,
    filtered_indices: Vec<usize>,
}

/// Renders the Live TV page.
pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    video: Option<&mut VideoFrame<'_>>,
    actions: &mut Vec<Action>,
) {
    if snap.settings.iptv_sources.is_empty() {
        empty_state(ui, snap, actions);
        return;
    }

    if let Some(video) = video {
        let stage_w = 2.0f32
            .mul_add(-MARGIN, ui.available_width())
            .clamp(320.0, 960.0);
        let stage_h = (stage_w * 9.0 / 16.0).min(480.0);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - stage_w) / 2.0).max(MARGIN));
            actions.extend(
                player_view::show(ui, video, vec2(stage_w, stage_h), false, false)
                    .into_iter()
                    .map(Action::Video),
            );
        });
    }

    let filter_id = ui.scope_id().with("tv-filter");
    let cache_id = ui.scope_id().with("tv-cache");
    let mut filter: FilterState = ui.data_mut(|d| d.get_temp(filter_id)).unwrap_or_default();
    if !filter.initialized {
        filter.initialized = true;
        filter.country = snap.settings.tv_country.clone().or_else(|| {
            let sys = system_country_code()?;
            snap.tv
                .channels
                .iter()
                .any(|ch| ch.country_code == sys)
                .then_some(sys)
        });
    }

    let mut cache: TvCache = ui.data_mut(|d| d.get_temp(cache_id)).unwrap_or_default();
    let channels_changed =
        cache.channel_count != snap.tv.channels.len() || cache.recent_len != snap.tv.recent.len();
    if channels_changed {
        cache.channel_count = snap.tv.channels.len();
        cache.recent_len = snap.tv.recent.len();
        cache.countries = distinct_countries(&snap.tv.channels)
            .into_iter()
            .map(|(c, n)| (c.to_owned(), n.to_owned()))
            .collect();
        cache.categories = distinct_categories(&snap.tv.channels)
            .into_iter()
            .map(str::to_owned)
            .collect();
    }
    if channels_changed || cache.filter != filter {
        cache.filter = filter.clone();
        cache.filtered_indices = filter_channel_indices(snap, &filter);
    }

    let has_offline = snap.tv.channels.iter().any(|ch| ch.offline);
    header(ui, snap, &cache.filtered_indices, has_offline, actions);
    errors_banner(ui, snap);

    let prev_country = filter.country.clone();
    filter_bar(ui, snap, &mut filter, &cache.countries, &cache.categories);
    if filter.country != prev_country {
        let mut settings = (*snap.settings).clone();
        settings.tv_country.clone_from(&filter.country);
        actions.push(Action::UpdateSettings(settings));
    }

    ui.data_mut(|d| {
        d.insert_temp(filter_id, filter);
        d.insert_temp(cache_id, cache);
    });

    ui.add_space(18.0);
    let cache: TvCache = ui.data_mut(|d| d.get_temp(cache_id)).unwrap_or_default();
    channel_grid(ui, snap, &cache.filtered_indices, actions);
    ui.add_space(40.0);
}

fn system_country_code() -> Option<String> {
    let lang = std::env::var("LANG")
        .or_else(|_| std::env::var("LC_ALL"))
        .ok()?;
    let region = lang.split('.').next()?.split('_').nth(1)?;
    let code = region.trim().to_ascii_uppercase();
    (code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic())).then_some(code)
}

fn empty_state(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let m3u_id = ui.scope_id().with("tv-empty-m3u");
    let mut m3u_input: String = ui.data_mut(|d| d.get_temp(m3u_id)).unwrap_or_default();

    ui.add_space(72.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(520.0);
        ui.label(icons::sized(Icon::Tv, 48.0).color(MUTED));
        ui.add_space(14.0);
        ui.label(RichText::new("No Live TV sources yet").size(24.0).strong());
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Add the iptv-org public directory or paste an M3U playlist URL or local .m3u path to start watching live channels.",
            )
            .size(14.0)
            .color(MUTED),
        );
        ui.add_space(22.0);

        if theme::primary_button(
            ui,
            &icons::with_label(Icon::Plus, "Add iptv-org public directory"),
        )
        .clicked()
        {
            add_source(snap, IptvSource::IptvOrg, actions);
        }

        ui.add_space(22.0);
        ui.label(
            RichText::new("Or add a custom M3U playlist")
                .size(13.0)
                .color(MUTED),
        );
        ui.add_space(8.0);

        let mut submit = false;
        ui.horizontal(|ui| {
            let input_width = 330.0;
            let total_width = input_width + 110.0;
            let pad = ((ui.available_width() - total_width) / 2.0).max(0.0);
            ui.add_space(pad);

            let edit = ui.add(
                TextEdit::singleline(&mut m3u_input)
                    .hint_text("https://example.com/playlist.m3u or /path/to/list.m3u")
                    .desired_width(input_width),
            );
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            let can_add = !m3u_input.trim().is_empty();
            if ui
                .add_enabled(
                    can_add,
                    egui::Button::new(RichText::new(icons::with_label(Icon::Plus, "Add M3U")).size(13.5))
                        .fill(SURFACE_HOVER)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(8)
                        .min_size(vec2(96.0, 32.0)),
                )
                .clicked()
            {
                submit = true;
            }
        });

        if submit {
            let location = m3u_input.trim().to_owned();
            if !location.is_empty() {
                add_source(
                    snap,
                    IptvSource::M3u {
                        name: String::new(),
                        location,
                    },
                    actions,
                );
                m3u_input.clear();
            }
        }
    });

    ui.data_mut(|d| d.insert_temp(m3u_id, m3u_input));
}

fn add_source(snap: &Snapshot, source: IptvSource, actions: &mut Vec<Action>) {
    let mut settings = (*snap.settings).clone();
    if !settings.iptv_sources.contains(&source) {
        settings.iptv_sources.push(source);
    }
    actions.push(Action::Send(Command::UpdateSettings(settings)));
    actions.push(Action::Send(Command::LoadIptv { refresh: true }));
}

fn header(
    ui: &mut Ui,
    snap: &Snapshot,
    filtered: &[usize],
    has_offline: bool,
    actions: &mut Vec<Action>,
) {
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new("Live TV").size(28.0).strong());
        ui.add_space(10.0);

        let total = snap.tv.channels.len();
        let count_text = if filtered.len() == total {
            format!("{total} channels")
        } else {
            format!("{} of {total} channels", filtered.len())
        };
        ui.label(RichText::new(count_text).size(13.5).color(MUTED));

        if snap.tv.loading || snap.tv.probing {
            ui.add_space(8.0);
            ui.add(egui::Spinner::new().size(15.0));
            let status = if snap.tv.loading {
                "Loading…"
            } else {
                "Checking…"
            };
            ui.label(RichText::new(status).size(12.5).color(MUTED));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(MARGIN);

            let refresh_btn = ui.add_enabled(
                !snap.tv.loading,
                egui::Button::new(
                    RichText::new(icons::with_label(Icon::RefreshCw, "Refresh")).size(13.0),
                )
                .fill(SURFACE)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(16)
                .min_size(vec2(0.0, 32.0)),
            );
            if refresh_btn
                .on_hover_text("Reload channels from configured IPTV sources")
                .clicked()
            {
                actions.push(Action::Send(Command::LoadIptv { refresh: true }));
            }

            let probe_btn = ui.add_enabled(
                !snap.tv.probing && !filtered.is_empty(),
                egui::Button::new(
                    RichText::new(icons::with_label(Icon::Zap, "Check playable")).size(13.0),
                )
                .fill(SURFACE)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(16)
                .min_size(vec2(0.0, 32.0)),
            );
            if probe_btn
                .on_hover_text("Probe up to 48 visible channels to see which streams are live")
                .clicked()
            {
                let visible_ids: Vec<String> = filtered
                    .iter()
                    .take(PROBE_LIMIT)
                    .filter_map(|&idx| snap.tv.channels.get(idx).map(|ch| ch.id.clone()))
                    .collect();
                actions.push(Action::Send(Command::ProbeIptv(visible_ids)));
            }

            if has_offline {
                let retry_btn = ui.add(
                    egui::Button::new(
                        RichText::new(icons::with_label(Icon::RotateCcw, "Retry offline"))
                            .size(13.0),
                    )
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(16)
                    .min_size(vec2(0.0, 32.0)),
                );
                if retry_btn
                    .on_hover_text(
                        "Clear offline marks so previously failed channels can be retried",
                    )
                    .clicked()
                {
                    actions.push(Action::Send(Command::ClearIptvOffline));
                }
            }
        });
    });
}

fn errors_banner(ui: &mut Ui, snap: &Snapshot) {
    if snap.tv.errors.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(MARGIN);
        ui.label(
            RichText::new(icons::icon(Icon::TriangleAlert))
                .size(13.5)
                .color(WARN),
        );
        let summary = snap
            .tv
            .errors
            .iter()
            .map(|(src, msg)| format!("{src}: {msg}"))
            .collect::<Vec<_>>()
            .join(" · ");
        ui.label(RichText::new(summary).size(12.5).color(WARN));
    });
}

fn filter_bar(
    ui: &mut Ui,
    _snap: &Snapshot,
    filter: &mut FilterState,
    countries: &[(String, String)],
    categories: &[String],
) {
    ui.add_space(14.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(MARGIN);

        ui.add(
            TextEdit::singleline(&mut filter.query)
                .hint_text(icons::with_label(
                    Icon::Search,
                    "Search all channels globally…",
                ))
                .desired_width(220.0),
        );
        if !filter.query.is_empty() {
            if ui
                .add(
                    egui::Button::new(RichText::new(icons::icon(Icon::X)).size(12.0).color(MUTED))
                        .frame(false),
                )
                .on_hover_text("Clear search")
                .clicked()
            {
                filter.query.clear();
            }
            if filter.country.is_some() {
                ui.label(
                    RichText::new("Searching all countries")
                        .size(12.0)
                        .color(MUTED),
                );
            }
        }

        ui.add_space(6.0);
        for (tab, label) in Tab::ALL {
            if theme::pill(ui, label, filter.tab == tab).clicked() {
                filter.tab = tab;
            }
        }

        ui.add_space(6.0);
        ui.checkbox(&mut filter.show_offline, "Show offline");

        ui.add_space(6.0);
        let selected_country = filter
            .country
            .as_deref()
            .and_then(|code| {
                countries
                    .iter()
                    .find(|(c, _)| c == code)
                    .map(|(c, name)| country_label(c, name))
            })
            .unwrap_or_else(|| "All countries".to_owned());

        egui::ComboBox::from_id_salt("tv-country-filter")
            .selected_text(selected_country)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut filter.country, None, "All countries");
                for (code, name) in countries {
                    ui.selectable_value(
                        &mut filter.country,
                        Some(code.clone()),
                        country_label(code, name),
                    );
                }
            });

        let selected_category = filter
            .category
            .as_deref()
            .unwrap_or("All categories")
            .to_owned();

        egui::ComboBox::from_id_salt("tv-category-filter")
            .selected_text(selected_category)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut filter.category, None, "All categories");
                for category in categories {
                    ui.selectable_value(
                        &mut filter.category,
                        Some(category.clone()),
                        category.as_str(),
                    );
                }
            });
    });
}

fn country_label(code: &str, name: &str) -> String {
    if name.is_empty() {
        code.to_owned()
    } else {
        format!("{name} ({code})")
    }
}

fn distinct_countries(channels: &[TvChannelView]) -> Vec<(&str, &str)> {
    let mut map: BTreeMap<&str, &str> = BTreeMap::new();
    for ch in channels {
        if !ch.country_code.is_empty() {
            map.entry(ch.country_code.as_str())
                .or_insert(ch.country_name.as_str());
        }
    }
    let mut list: Vec<(&str, &str)> = map.into_iter().collect();
    list.sort_by_cached_key(|(code, name)| {
        let key = if name.is_empty() { *code } else { *name };
        (key.to_lowercase(), (*code).to_owned())
    });
    list
}

fn distinct_categories(channels: &[TvChannelView]) -> Vec<&str> {
    let set: BTreeSet<&str> = channels
        .iter()
        .flat_map(|ch| ch.categories.iter().map(String::as_str))
        .filter(|cat| !cat.is_empty())
        .collect();
    let mut list: Vec<&str> = set.into_iter().collect();
    list.sort_by_cached_key(|cat| cat.to_lowercase());
    list
}

fn filter_channel_indices(snap: &Snapshot, filter: &FilterState) -> Vec<usize> {
    let query_lower = filter.query.trim().to_lowercase();
    let global_search = !query_lower.is_empty();
    let mut list: Vec<usize> = snap
        .tv
        .channels
        .iter()
        .enumerate()
        .filter(|(_, ch)| {
            if !filter.show_offline && ch.offline {
                return false;
            }
            match filter.tab {
                Tab::All => {}
                Tab::Favorites => {
                    if !ch.favorite {
                        return false;
                    }
                }
                Tab::Recent => {
                    if !snap.tv.recent.iter().any(|id| id == &ch.id) {
                        return false;
                    }
                }
            }
            if !global_search
                && let Some(code) = &filter.country
                && &ch.country_code != code
            {
                return false;
            }
            if let Some(cat) = &filter.category
                && !ch.categories.iter().any(|c| c == cat)
            {
                return false;
            }
            query_lower.is_empty() || ch.name.to_lowercase().contains(&query_lower)
        })
        .map(|(idx, _)| idx)
        .collect();

    if filter.tab == Tab::Recent {
        list.sort_by_key(|&idx| {
            let ch_id = &snap.tv.channels[idx].id;
            snap.tv
                .recent
                .iter()
                .position(|id| id == ch_id)
                .unwrap_or(usize::MAX)
        });
    }
    list
}

fn channel_grid(ui: &mut Ui, snap: &Snapshot, channels: &[usize], actions: &mut Vec<Action>) {
    if channels.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            let msg = if snap.tv.loading {
                "Loading Live TV channels…"
            } else if snap.tv.channels.is_empty() {
                "No channels loaded yet. Click Refresh to fetch your sources."
            } else {
                "No channels match the current filters."
            };
            ui.label(RichText::new(msg).size(14.0).color(MUTED));
        });
        return;
    }

    let available = 2.0f32
        .mul_add(-MARGIN, ui.available_width())
        .max(CARD_MIN_WIDTH);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small positive column count"
    )]
    let cols = ((available + GAP) / (CARD_MIN_WIDTH + GAP))
        .floor()
        .max(1.0) as usize;
    #[expect(clippy::cast_precision_loss, reason = "small positive column count")]
    let cols_f = cols as f32;
    let card_width =
        (GAP.mul_add(-(cols_f - 1.0), available) / cols_f).clamp(CARD_MIN_WIDTH, CARD_MAX_WIDTH);
    let total_rows = channels.len().div_ceil(cols);
    let row_height = CARD_HEIGHT + GAP;

    egui::ScrollArea::vertical()
        .id_salt("tv-virtual-grid")
        .auto_shrink([false, false])
        .show_rows(ui, row_height, total_rows, |ui, row_range| {
            for row_idx in row_range {
                let start = row_idx * cols;
                let end = (start + cols).min(channels.len());
                ui.horizontal(|ui| {
                    ui.add_space(MARGIN);
                    ui.spacing_mut().item_spacing.x = GAP;
                    for &ch_idx in &channels[start..end] {
                        if let Some(ch) = snap.tv.channels.get(ch_idx) {
                            channel_card(ui, ch, card_width, actions);
                        }
                    }
                });
                ui.add_space(GAP);
            }
        });
}

fn channel_card(ui: &mut Ui, ch: &TvChannelView, width: f32, actions: &mut Vec<Action>) {
    let (rect, card_resp) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
    let card_resp = card_resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    let fav_size = 28.0;
    let fav_rect = Rect::from_min_size(
        rect.right_top() + vec2(-(fav_size + 8.0), 8.0),
        vec2(fav_size, fav_size),
    );
    let fav_hovered = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| fav_rect.contains(pos));

    let fill = if card_resp.hovered() && !fav_hovered {
        SURFACE_HOVER
    } else {
        SURFACE
    };
    let stroke_color = if card_resp.hovered() && !fav_hovered {
        Color32::from_white_alpha(45)
    } else {
        BORDER
    };

    ui.painter().rect_filled(rect, 10, fill);
    ui.painter()
        .rect_stroke(rect, 10, Stroke::new(1.0, stroke_color), StrokeKind::Inside);

    // Logo or initial badge on the left.
    let logo_size = 56.0;
    let logo_rect = Rect::from_min_size(
        rect.left_top() + vec2(14.0, (CARD_HEIGHT - logo_size) / 2.0),
        vec2(logo_size, logo_size),
    );
    let (top_color, bottom_color) = theme::title_colors(&ch.name);
    ui.painter().rect_filled(logo_rect, 8, bottom_color);
    theme::vertical_gradient(ui, logo_rect.shrink(2.0), top_color, bottom_color);
    let initial = channel_initials(&ch.name);
    ui.painter().text(
        logo_rect.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        FontId::proportional(18.0),
        TEXT,
    );
    if let Some(url) = ch.logo.as_deref().filter(|u| !u.is_empty()) {
        theme::paint_cover(ui, url, logo_rect, 1.0, 8);
    }

    // Channel name and metadata badges.
    let text_left = logo_rect.right() + 12.0;
    let text_right = fav_rect.left() - 6.0;
    let text_width = (text_right - text_left).max(40.0);

    let title_rect = Rect::from_min_size(
        egui::pos2(text_left, rect.top() + 18.0),
        vec2(text_width, 24.0),
    );
    let mut title_ui = ui.new_child(egui::UiBuilder::new().max_rect(title_rect));
    title_ui
        .add(egui::Label::new(RichText::new(&ch.name).size(14.5).strong().color(TEXT)).truncate());

    let meta_rect = Rect::from_min_size(
        egui::pos2(text_left, rect.top() + 48.0),
        vec2(text_width + 24.0, 24.0),
    );
    let mut meta_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(meta_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    meta_ui.spacing_mut().item_spacing.x = 6.0;

    if ch.live_verified {
        let (dot_rect, _) = meta_ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
        meta_ui
            .painter()
            .circle_filled(dot_rect.center(), 4.0, GOOD);
        meta_ui.label(RichText::new("LIVE").size(11.0).strong().color(GOOD));
    }
    if ch.offline {
        tag(&mut meta_ui, "Offline", ERROR);
    }
    if !ch.country_code.is_empty() {
        tag(&mut meta_ui, &ch.country_code, MUTED);
    }
    if let Some(quality) = ch.quality.as_deref().filter(|q| !q.is_empty()) {
        tag(&mut meta_ui, quality, MUTED);
    }

    // Favorite toggle button.
    let fav_color = if ch.favorite { ACCENT } else { MUTED };
    let fav_btn = ui
        .put(
            fav_rect,
            egui::Button::new(
                RichText::new(icons::icon(Icon::Heart))
                    .size(14.0)
                    .color(fav_color),
            )
            .frame(false),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if ch.favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        });

    if fav_btn.clicked() {
        actions.push(Action::Send(Command::ToggleFavoriteChannel(ch.id.clone())));
    } else if card_resp.clicked() && !fav_hovered {
        actions.push(Action::Send(Command::PlayChannel(ch.id.clone())));
    }
}

fn tag(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::NONE
        .fill(Color32::from_black_alpha(90))
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(5, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(color));
        });
}

fn channel_initials(name: &str) -> String {
    let mut chars = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase);
    let initials: String = chars.by_ref().collect();
    if initials.is_empty() {
        "TV".to_owned()
    } else {
        initials
    }
}
