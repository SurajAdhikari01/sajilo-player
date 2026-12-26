//! Live TV page: browse, filter, probe, favorite, and play IPTV channels.

use crate::ui::i18n::{t, tf};
use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, RichText, Sense, TextEdit, Ui, vec2,
};
use torrent::controller::{Command, Snapshot, TvChannelView};
use torrent::iptv::IptvSource;

use super::Action;
use super::access::Named as _;
use super::icons::{self, Icon};
use super::player_view::{self, VideoFrame};
use super::theme::{self, ACCENT, MARGIN};

const CARD_MIN_WIDTH: f32 = 250.0;
const CARD_MAX_WIDTH: f32 = 380.0;
const CARD_HEIGHT: f32 = 76.0;
const GAP: f32 = 14.0;
const PROBE_LIMIT: usize = 48;

/// Which subset of channels is shown.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    All,
    Favorites,
    Recent,
    /// What is on, by the hour.
    Guide,
}

impl Tab {
    const ALL: [(Self, &'static str); 4] = [
        (Self::All, "All"),
        (Self::Favorites, "Favorites"),
        (Self::Recent, "Recent"),
        (Self::Guide, "Guide"),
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
    /// The channel list the rest was worked out from.
    from: Option<torrent::controller::Shared<torrent::controller::TvView>>,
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
        let has_fresh = video.texture.is_some();
        let live_fade =
            ui.ctx()
                .animate_bool_with_time(ui.scope_id().with("tv-live-fade"), has_fresh, 0.18);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let left_pad = ((ui.available_width() - stage_w) / 2.0).max(MARGIN);
            ui.add_space(left_pad);
            let stage_rect = Rect::from_min_size(ui.cursor().min, vec2(stage_w, stage_h));
            actions.extend(
                player_view::show(ui, video, vec2(stage_w, stage_h), player_view::Place::Page)
                    .into_iter()
                    .map(Action::Video),
            );
            if live_fade < 1.0
                && let Some(ch) = snap.now_playing_live.as_ref()
            {
                paint_channel_loading(ui, stage_rect, ch, 1.0 - live_fade);
            }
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
    let channels_changed = !cache.from.as_ref().is_some_and(|from| from.same(&snap.tv));
    if channels_changed {
        cache.from = Some(snap.tv.clone());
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
    ui.data_mut(|d| {
        d.insert_temp(
            egui::Id::NULL.with("tv-filtered-count"),
            cache.filtered_indices.len(),
        );
    });
    errors_banner(ui, snap);

    let prev_country = filter.country.clone();
    filter_bar(
        ui,
        snap,
        &mut filter,
        &cache.countries,
        &cache.categories,
        &cache.filtered_indices,
        has_offline,
        actions,
    );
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
    if cache.filter.tab == Tab::Guide {
        super::tv_guide::show(ui, snap, &cache.filtered_indices, actions);
        return;
    }
    if channel_grid(ui, snap, &cache.filtered_indices, actions) {
        ui.data_mut(|d| {
            d.insert_temp(
                filter_id,
                FilterState {
                    initialized: true,
                    show_offline: true,
                    ..FilterState::default()
                },
            );
        });
    }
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
        ui.label(icons::sized(Icon::Tv, 48.0).color(theme::muted()));
        ui.add_space(14.0);
        ui.label(RichText::new(t("No Live TV sources yet")).size(24.0).strong());
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                t("Add the iptv-org public directory or paste an M3U playlist URL or local .m3u path to start watching live channels."),
            )
            .size(14.0)
            .color(theme::muted()),
        );
        ui.add_space(22.0);

        if theme::primary_button(
            ui,
            &icons::with_label(Icon::Plus, t("Add iptv-org public directory")),
        )
        .clicked()
        {
            add_source(snap, IptvSource::IptvOrg, actions);
        }

        ui.add_space(22.0);
        ui.label(
            RichText::new(t("Or add a custom M3U playlist"))
                .size(13.0)
                .color(theme::muted()),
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
                    .hint_text(t("https://example.com/playlist.m3u or /path/to/list.m3u"))
                    .desired_width(input_width),
            );
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            let can_add = !m3u_input.trim().is_empty();
            if theme::Btn::new(&icons::with_label(Icon::Plus, t("Add M3U")), theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(can_add)
                .min_width(96.0)
                .show(ui)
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

fn errors_banner(ui: &mut Ui, snap: &Snapshot) {
    if snap.tv.errors.is_empty() {
        return;
    }
    ui.add_space(10.0);
    let summary = snap
        .tv
        .errors
        .iter()
        .map(|(src, msg)| format!("{src}: {msg}"))
        .collect::<Vec<_>>()
        .join(" · ");
    let summary = icons::with_label(Icon::TriangleAlert, &summary);
    #[expect(clippy::cast_possible_truncation, reason = "a small margin")]
    theme::note(
        ui,
        MARGIN as i8,
        RichText::new(summary).size(12.5).color(theme::warn()),
    );
}

fn filter_bar(
    ui: &mut Ui,
    snap: &Snapshot,
    filter: &mut FilterState,
    countries: &[(String, String)],
    categories: &[String],
    filtered: &[usize],
    has_offline: bool,
    actions: &mut Vec<Action>,
) {
    ui.add_space(18.0);
    let line = ui.available_rect_before_wrap().shrink2(vec2(MARGIN, 0.0));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(line));
    inner.horizontal_wrapped(|ui| {
        theme::control_style(ui);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);

        // Search input, the same height as the tabs beside it.
        let search_id = ui.make_persistent_id("tv-channel-search");
        let focused = ui.ctx().memory(|m| m.has_focus(search_id));
        egui::Frame::new()
            .fill(theme::surface())
            .stroke(egui::Stroke::new(
                1.0,
                if focused {
                    theme::ACCENT
                } else {
                    theme::border()
                },
            ))
            .corner_radius(theme::CONTROL_RADIUS)
            .inner_margin(vec2(10.0, 3.0))
            .show(ui, |ui| {
                ui.set_height(theme::CONTROL_H - 8.0);
                ui.spacing_mut().interact_size.y = 0.0;
                ui.set_width(180.0);
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(icons::icon(Icon::Search)).size(13.5).color(
                        if focused {
                            theme::text()
                        } else {
                            theme::muted()
                        },
                    ));
                    let clear_w = if filter.query.is_empty() { 0.0 } else { 22.0 };
                    ui.add(
                        TextEdit::singleline(&mut filter.query)
                            .id(search_id)
                            .frame(egui::Frame::NONE)
                            .align(egui::Align2::LEFT_CENTER)
                            .font(egui::FontId::proportional(13.5))
                            .hint_text(
                                RichText::new(t("Filter channels"))
                                    .size(13.5)
                                    .color(theme::muted()),
                            )
                            .desired_width(ui.available_width() - clear_w),
                    );
                    if !filter.query.is_empty()
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new(icons::icon(Icon::X))
                                        .size(12.0)
                                        .color(theme::muted()),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t("Clear search"))
                            .clicked()
                    {
                        filter.query.clear();
                    }
                });
            });

        // Segmented tab bar: All | Favorites | Recent
        let labels: Vec<String> = Tab::ALL.iter().map(|(_, l)| (*l).to_owned()).collect();
        let selected = Tab::ALL
            .iter()
            .position(|(t, _)| *t == filter.tab)
            .unwrap_or(0);
        if let Some(idx) = theme::segmented_tabs(
            ui,
            ui.scope_id().with("tv-tabs"),
            &labels,
            selected,
            true,
            true,
            72.0,
            theme::CONTROL_H,
        ) {
            filter.tab = Tab::ALL[idx].0;
        }

        let selected_country = filter
            .country
            .as_deref()
            .and_then(|code| {
                countries
                    .iter()
                    .find(|(c, _)| c == code)
                    .map(|(c, name)| country_label(c, name))
            })
            .unwrap_or_else(|| t("All countries").to_owned());

        egui::ComboBox::from_id_salt("tv-country-filter")
            .selected_text(RichText::new(selected_country).size(14.0))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut filter.country, None, t("All countries"));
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
            .unwrap_or_else(|| t("All categories"))
            .to_owned();

        egui::ComboBox::from_id_salt("tv-category-filter")
            .selected_text(RichText::new(selected_category).size(14.0))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut filter.category, None, t("All categories"));
                for category in categories {
                    ui.selectable_value(
                        &mut filter.category,
                        Some(category.clone()),
                        category.as_str(),
                    );
                }
            });

        // Stream health utilities
        let hide_offline = !filter.show_offline;
        let (offline_icon, offline_text, offline_kind) = if hide_offline {
            (Icon::EyeOff, t("Hide offline"), theme::Kind::Chip)
        } else {
            (Icon::Eye, t("Showing offline"), theme::Kind::Secondary)
        };
        if theme::Btn::new(&icons::with_label(offline_icon, offline_text), offline_kind)
            .size(theme::Size::Control)
            .show(ui)
            .clicked()
        {
            filter.show_offline = !filter.show_offline;
        }

        if theme::Btn::new(
            &icons::with_label(Icon::Zap, t("Check playable")),
            theme::Kind::Chip,
        )
        .size(theme::Size::Control)
        .enabled(!snap.tv.probing && !filtered.is_empty())
        .show(ui)
        .on_hover_text(t(
            "Probe up to 48 visible channels to see which streams are live",
        ))
        .clicked()
        {
            let visible_ids: Vec<String> = filtered
                .iter()
                .take(PROBE_LIMIT)
                .filter_map(|&idx| snap.tv.channels.get(idx).map(|ch| ch.id.clone()))
                .collect();
            actions.push(Action::Send(Command::ProbeIptv(visible_ids)));
        }

        if has_offline
            && theme::Btn::new(
                &icons::with_label(Icon::RotateCcw, t("Retry offline")),
                theme::Kind::Chip,
            )
            .size(theme::Size::Control)
            .show(ui)
            .on_hover_text(t(
                "Clear offline marks so previously failed channels can be retried",
            ))
            .clicked()
        {
            actions.push(Action::Send(Command::ClearIptvOffline));
        }

        if theme::Btn::new(&icons::icon(Icon::RefreshCw), theme::Kind::Chip)
            .size(theme::Size::Control)
            .enabled(!snap.tv.loading)
            .min_width(32.0)
            .show(ui)
            .on_hover_text(t("Reload channels from configured IPTV sources"))
            .pipe_name("Reload channels")
            .clicked()
        {
            actions.push(Action::Send(Command::LoadIptv { refresh: true }));
        }

        if snap.tv.loading || snap.tv.probing {
            ui.add(egui::Spinner::new().size(15.0));
        }
    });
    ui.advance_cursor_after_rect(inner.min_rect());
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
                Tab::All | Tab::Guide => {}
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

/// The channels as cards. Returns whether to clear the filters, when they leave
/// nothing.
fn channel_grid(
    ui: &mut Ui,
    snap: &Snapshot,
    channels: &[usize],
    actions: &mut Vec<Action>,
) -> bool {
    if channels.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            let msg = if snap.tv.loading {
                t("Loading Live TV channels…")
            } else if snap.tv.channels.is_empty() {
                t("No channels loaded yet.")
            } else {
                t("No channels match the current filters.")
            };
            ui.label(RichText::new(msg).size(14.0).color(theme::muted()));
        });
        let mut clear = false;
        if !snap.tv.loading {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                if snap.tv.channels.is_empty() {
                    if theme::primary_button(ui, t("Refresh")).clicked() {
                        actions.push(Action::Send(Command::LoadIptv { refresh: true }));
                    }
                } else {
                    clear = theme::secondary_button(ui, t("Clear filters")).clicked();
                }
            });
        }
        return clear;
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
                            channel_card(ui, ch, snap, card_width, actions);
                        }
                    }
                });
                ui.add_space(GAP);
            }
        });
    false
}

/// What is on now in place of the channel's details, with how far it is.
/// False when the guide doesn't say.
fn on_now(ui: &mut Ui, ch: &TvChannelView, snap: &Snapshot, card: Rect) -> bool {
    let now = torrent::library::now_secs();
    let (Some(on), next) = snap.guide.now_next(&ch.id, now) else {
        return false;
    };
    ui.add(
        egui::Label::new(RichText::new(&on.title).size(12.5).color(theme::muted()))
            .truncate()
            .selectable(false),
    );
    let line = Rect::from_min_size(
        egui::pos2(card.left() + 72.0, card.bottom() - 10.0),
        vec2(card.width() - 84.0, 2.0),
    );
    theme::progress_on_card(ui, line, super::tv_guide::passed(on, now), ACCENT);
    if let Some(next) = next
        && ui.rect_contains_pointer(card)
    {
        egui::Tooltip::always_open(
            ui.ctx().clone(),
            ui.layer_id(),
            ui.scope_id().with("tv-next"),
            egui::PopupAnchor::Pointer,
        )
        .show(|ui| {
            ui.label(tf(format!(
                "{} until {}. Then {}.",
                on.title,
                super::tv_guide::clock(on.stop),
                next.title
            )));
        });
    }
    true
}

fn channel_card(
    ui: &mut Ui,
    ch: &TvChannelView,
    snap: &Snapshot,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, card_resp) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
    let card_resp =
        super::access::button(card_resp, &ch.name).on_hover_cursor(egui::CursorIcon::PointingHand);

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
        theme::surface_hover()
    } else if ch.live_verified {
        theme::surface_highest()
    } else {
        theme::surface()
    };
    ui.painter().rect_filled(rect, theme::RADIUS_MD, fill);

    // Logo or initial badge on the left.
    let logo_size = 48.0;
    let logo_rect = Rect::from_min_size(
        rect.left_top() + vec2(12.0, (CARD_HEIGHT - logo_size) / 2.0),
        vec2(logo_size, logo_size),
    );
    let badge_bg = if ch.live_verified {
        ACCENT
    } else {
        theme::surface_highest()
    };
    ui.painter()
        .rect_filled(logo_rect, theme::RADIUS_SM, badge_bg);
    let initial = channel_initials(&ch.name);
    ui.painter().text(
        logo_rect.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        FontId::proportional(15.0),
        if ch.live_verified {
            Color32::WHITE
        } else {
            theme::text()
        },
    );
    if let Some(url) = ch.logo.as_deref().filter(|u| !u.is_empty()) {
        theme::paint_logo(ui, url, logo_rect.shrink(4.0));
    }

    // Channel name and compact monospace metadata.
    let text_left = logo_rect.right() + 12.0;
    let text_right = fav_rect.left() - 6.0;
    let text_width = (text_right - text_left).max(40.0);

    let title_rect = Rect::from_min_size(
        egui::pos2(text_left, rect.top() + 16.0),
        vec2(text_width, 22.0),
    );
    let mut title_ui = ui.new_child(egui::UiBuilder::new().max_rect(title_rect));
    title_ui.add(
        egui::Label::new(
            RichText::new(&ch.name)
                .size(14.5)
                .strong()
                .color(theme::text()),
        )
        .truncate(),
    );

    let meta_rect = Rect::from_min_size(
        egui::pos2(text_left, rect.top() + 40.0),
        vec2(text_width + 20.0, 20.0),
    );
    let mut meta_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(meta_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    meta_ui.spacing_mut().item_spacing.x = 5.0;

    let mut parts = Vec::new();
    if !ch.country_code.is_empty() {
        parts.push(ch.country_code.clone());
    }
    if let Some(quality) = ch.quality.as_deref().filter(|q| !q.is_empty()) {
        parts.push(quality.to_owned());
    }
    if on_now(&mut meta_ui, ch, snap, rect) {
        // Said by the guide.
    } else if ch.live_verified {
        meta_ui.label(
            RichText::new(t("LIVE"))
                .font(FontId::monospace(11.0))
                .strong()
                .color(ACCENT),
        );
        if !parts.is_empty() {
            meta_ui.label(
                RichText::new(format!("· {}", parts.join(" · ")))
                    .font(FontId::monospace(11.0))
                    .color(theme::muted()),
            );
        }
    } else if ch.offline {
        meta_ui.label(
            RichText::new(t("OFFLINE"))
                .font(FontId::monospace(11.0))
                .color(theme::error()),
        );
        if !parts.is_empty() {
            meta_ui.label(
                RichText::new(format!("· {}", parts.join(" · ")))
                    .font(FontId::monospace(11.0))
                    .color(theme::muted()),
            );
        }
    } else if !parts.is_empty() {
        meta_ui.label(
            RichText::new(parts.join(" · "))
                .font(FontId::monospace(11.0))
                .color(theme::muted()),
        );
    }

    // Favorite toggle button: always visible when favorited, shown on hover otherwise.
    let show_fav = ch.favorite || card_resp.hovered() || fav_hovered;
    let fav_color = if ch.favorite { ACCENT } else { theme::muted() };
    let fav_btn = ui
        .put(
            fav_rect,
            egui::Button::new(
                RichText::new(if show_fav {
                    icons::icon(Icon::Heart)
                } else {
                    String::new()
                })
                .size(14.0)
                .color(fav_color),
            )
            .frame(false),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if ch.favorite {
            t("Remove from favorites")
        } else {
            t("Add to favorites")
        });

    if fav_btn.clicked() {
        actions.push(Action::Send(Command::ToggleFavoriteChannel(ch.id.clone())));
    } else if card_resp.clicked() && !fav_hovered {
        actions.push(Action::Send(Command::PlayChannel(ch.id.clone())));
    }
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

fn paint_channel_loading(ui: &Ui, rect: Rect, ch: &torrent::controller::TvChannelView, alpha: f32) {
    ui.ctx().request_repaint();
    let (top, bottom) = theme::title_colors(&ch.name);
    theme::vertical_gradient(
        ui,
        rect,
        top.gamma_multiply(0.35 * alpha),
        bottom.gamma_multiply(0.28 * alpha),
    );
    ui.painter()
        .rect_filled(rect, 0, theme::scrim(195).gamma_multiply(alpha));

    let center = rect.center();
    let logo_rect = Rect::from_center_size(egui::pos2(center.x, center.y - 26.0), vec2(56.0, 56.0));
    if let Some(logo) = ch.logo.as_deref().filter(|u| !u.is_empty()) {
        theme::paint_logo(ui, logo, logo_rect);
    } else {
        ui.painter().rect_filled(
            logo_rect,
            theme::RADIUS_MD,
            theme::surface_highest().gamma_multiply(alpha),
        );
        ui.painter().text(
            logo_rect.center(),
            egui::Align2::CENTER_CENTER,
            channel_initials(&ch.name),
            FontId::proportional(20.0),
            theme::text().gamma_multiply(alpha),
        );
    }

    ui.painter().text(
        egui::pos2(center.x, center.y + 18.0),
        egui::Align2::CENTER_CENTER,
        &ch.name,
        FontId::proportional(17.0),
        theme::text().gamma_multiply(alpha),
    );

    // Subtle pulsing/moving thin crimson progress bar.
    let bar_w = (rect.width() * 0.30).clamp(140.0, 280.0);
    let bar_rect = Rect::from_center_size(egui::pos2(center.x, center.y + 44.0), vec2(bar_w, 3.5));
    ui.painter()
        .rect_filled(bar_rect, 2, theme::border().gamma_multiply(alpha));
    let t = (theme::anim_time(ui) * 0.9).fract();
    let seg_w = bar_w * 0.35;
    let start_x = (bar_w - seg_w).mul_add((t * std::f32::consts::PI).sin(), bar_rect.left());
    let seg_rect = Rect::from_min_size(egui::pos2(start_x, bar_rect.top()), vec2(seg_w, 3.5));
    ui.painter()
        .rect_filled(seg_rect, 2, ACCENT.gamma_multiply(alpha));
}
