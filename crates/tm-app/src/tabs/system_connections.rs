//! Global Network Connections tab (TCPView-style): system-wide TCP/UDP
//! endpoints across all processes with filter tiles, delta highlighting,
//! process attribution, and single-socket TCP termination.

use eframe::egui;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tm_core::i18n::{self, K};
use tm_platform::actions::{ConnectionProtocol, SystemConnection, TcpState};

use crate::app::{ProcessIdentity, Tab, TaskManApp};
use crate::icons::Icon;
use crate::tabs::inspector::{self, Poll};
use crate::theme;
use crate::widgets::menu;
use crate::widgets::tablekit::{self, TmColumn};

const TABLE_ID: &str = "sys_connections";
const REFRESH_FLOOR: Duration = Duration::from_secs(1);
const NEW_HIGHLIGHT: Duration = Duration::from_secs(2);
const CLOSED_HIGHLIGHT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Established,
    Listening,
    Udp,
}

type ConnKey = (u32, ConnectionProtocol, SocketAddr, Option<SocketAddr>);

#[derive(Clone)]
struct ClosedRow {
    conn: SystemConnection,
    closed_at: Instant,
}

pub struct State {
    poll: Poll<Vec<SystemConnection>>,
    rows: Option<Result<Vec<SystemConnection>, String>>,
    stale: Option<String>,
    filter: Filter,
    sort: tablekit::SortState,
    selected: Option<ConnKey>,
    prev_keys: HashSet<ConnKey>,
    new_until: HashMap<ConnKey, Instant>,
    recently_closed: Vec<ClosedRow>,
    initialized_delta: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            poll: Poll::default(),
            rows: None,
            stale: None,
            filter: Filter::All,
            sort: tablekit::SortState::new(0, true),
            selected: None,
            prev_keys: HashSet::new(),
            new_until: HashMap::new(),
            recently_closed: Vec::new(),
            initialized_delta: false,
        }
    }
}

impl State {
    pub fn request_refresh(&mut self) {
        self.poll.request();
    }
}

fn key_of(c: &SystemConnection) -> ConnKey {
    (c.pid, c.protocol, c.local, c.remote)
}

fn columns() -> Vec<TmColumn> {
    vec![
        TmColumn::text("process", i18n::tr(K::ColProcess), 190.0),
        TmColumn::num("pid", i18n::tr(K::ColPid), 75.0),
        TmColumn::text("protocol", i18n::tr(K::ColProtocol), 80.0),
        TmColumn::text("local", i18n::tr(K::ColLocalEndpoint), 210.0),
        TmColumn::text("remote", i18n::tr(K::ColRemoteEndpoint), 210.0),
        TmColumn::text("status", i18n::tr(K::ColStatus), 130.0),
    ]
}

fn protocol_label(p: ConnectionProtocol) -> &'static str {
    match p {
        ConnectionProtocol::Tcp => "TCP",
        ConnectionProtocol::Tcp6 => "TCP6",
        ConnectionProtocol::Udp => "UDP",
        ConnectionProtocol::Udp6 => "UDP6",
    }
}

fn state_label(s: Option<TcpState>) -> String {
    match s {
        Some(TcpState::Closed) => "CLOSED".to_string(),
        Some(TcpState::Listen) => "LISTENING".to_string(),
        Some(TcpState::SynSent) => "SYN_SENT".to_string(),
        Some(TcpState::SynReceived) => "SYN_RCVD".to_string(),
        Some(TcpState::Established) => "ESTABLISHED".to_string(),
        Some(TcpState::FinWait1) => "FIN_WAIT_1".to_string(),
        Some(TcpState::FinWait2) => "FIN_WAIT_2".to_string(),
        Some(TcpState::CloseWait) => "CLOSE_WAIT".to_string(),
        Some(TcpState::Closing) => "CLOSING".to_string(),
        Some(TcpState::LastAck) => "LAST_ACK".to_string(),
        Some(TcpState::TimeWait) => "TIME_WAIT".to_string(),
        Some(TcpState::DeleteTcb) => "DELETE_TCB".to_string(),
        Some(TcpState::Other(v)) => format!("STATE({v})"),
        None => "—".to_string(),
    }
}

fn is_udp(p: ConnectionProtocol) -> bool {
    matches!(p, ConnectionProtocol::Udp | ConnectionProtocol::Udp6)
}

pub fn show(app: &mut TaskManApp, ui: &mut egui::Ui) {
    let pal = theme::palette(ui);
    let ctx = ui.ctx().clone();

    if !app.actions.supports_system_connections() {
        ui.centered_and_justified(|ui| {
            ui.label(i18n::tr(K::ModuleThreadsUnavailable));
        });
        return;
    }

    // Drain finished background poll & update delta highlights
    if let Some(res) = app.sys_connections.poll.take() {
        let now = Instant::now();
        if let Ok(ref list) = res {
            let mut next_keys = HashSet::with_capacity(list.len());
            for c in list {
                let k = key_of(c);
                next_keys.insert(k);
                if app.sys_connections.initialized_delta
                    && !app.sys_connections.prev_keys.contains(&k)
                {
                    app.sys_connections.new_until.insert(k, now + NEW_HIGHLIGHT);
                }
            }
            if app.sys_connections.initialized_delta
                && let Some(Ok(old_list)) = &app.sys_connections.rows
            {
                for old in old_list {
                    let k = key_of(old);
                    if !next_keys.contains(&k) {
                        app.sys_connections.recently_closed.push(ClosedRow {
                            conn: SystemConnection {
                                state: Some(TcpState::Closed),
                                ..old.clone()
                            },
                            closed_at: now,
                        });
                    }
                }
            }
            app.sys_connections.prev_keys = next_keys;
            app.sys_connections.initialized_delta = true;
        }
        inspector::merge(
            &mut app.sys_connections.rows,
            &mut app.sys_connections.stale,
            res,
        );
    }

    let now = Instant::now();
    app.sys_connections
        .new_until
        .retain(|_, until| *until > now);
    app.sys_connections
        .recently_closed
        .retain(|r| now.duration_since(r.closed_at) < CLOSED_HIGHLIGHT);

    let every = inspector::page_interval(app.shared.settings.update_speed, REFRESH_FLOOR);
    if app.sys_connections.poll.due(now, every) {
        let actions = app.actions.clone();
        app.sys_connections
            .poll
            .start(&ctx, "tm-sys-connections", move || {
                actions.list_system_connections().map_err(|e| e.to_string())
            });
    }

    // Map PID -> process name & creation identity from latest snapshot
    let mut proc_names: HashMap<u32, String> = HashMap::new();
    let mut proc_epochs: HashMap<u32, Option<i64>> = HashMap::new();
    if let Some(snap) = app.latest_snapshot() {
        for p in &snap.processes {
            proc_names.insert(p.pid, p.name.clone());
            proc_epochs.insert(p.pid, p.start_epoch_s);
        }
    }

    // Header bar
    let selected_conn = app.sys_connections.selected.and_then(|sel| {
        app.sys_connections
            .rows
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|list| list.iter().find(|c| key_of(c) == sel).cloned())
    });
    let can_close_selected = selected_conn.as_ref().is_some_and(|c| {
        matches!(c.protocol, ConnectionProtocol::Tcp)
            && c.remote.is_some()
            && c.state != Some(TcpState::Listen)
    });

    crate::app_ui::tab_header(
        app,
        ui,
        &pal,
        |app, ui| {
            if crate::app_ui::header_cmd_button(
                ui,
                &pal,
                Icon::Close,
                i18n::tr(K::CloseTcpConnection),
                can_close_selected,
            ) && let Some(c) = &selected_conn
                && let Some(remote) = c.remote
            {
                let actions = app.actions.clone();
                let local = c.local;
                app.run_shell_action(ui.ctx(), move || {
                    actions.close_tcp_connection(local, remote)
                });
                app.sys_connections.request_refresh();
            }
            if crate::app_ui::header_cmd_button(
                ui,
                &pal,
                Icon::Restart,
                i18n::tr(K::RefreshNow),
                true,
            ) {
                app.sys_connections.request_refresh();
            }
        },
        |app, ui| {
            if menu::item(ui, i18n::tr(K::RefreshNow)).clicked() {
                app.sys_connections.request_refresh();
                ui.close();
            }
        },
    );

    let Some(res) = &app.sys_connections.rows else {
        ui.centered_and_justified(|ui| ui.label(i18n::tr(K::GatheringData)));
        return;
    };
    let live_list = match res {
        Ok(list) => list,
        Err(err) => {
            ui.centered_and_justified(|ui| ui.colored_label(pal.heat_high, err));
            return;
        }
    };

    let total_count = live_list.len();
    let est_count = live_list
        .iter()
        .filter(|c| c.state == Some(TcpState::Established))
        .count();
    let listen_count = live_list
        .iter()
        .filter(|c| c.state == Some(TcpState::Listen))
        .count();
    let udp_count = live_list.iter().filter(|c| is_udp(c.protocol)).count();

    // Filter tiles + summary strip
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        for (f, label) in [
            (
                Filter::All,
                format!("{} ({total_count})", i18n::tr(K::FilterAll)),
            ),
            (
                Filter::Established,
                format!("{} ({est_count})", i18n::tr(K::FilterEstablished)),
            ),
            (
                Filter::Listening,
                format!("{} ({listen_count})", i18n::tr(K::FilterListening)),
            ),
            (
                Filter::Udp,
                format!("{} ({udp_count})", i18n::tr(K::FilterUdp)),
            ),
        ] {
            if ui
                .selectable_label(app.sys_connections.filter == f, label)
                .clicked()
            {
                app.sys_connections.filter = f;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(i18n::trf(
                    K::ConnectionsSummary,
                    &[
                        &total_count.to_string(),
                        &est_count.to_string(),
                        &listen_count.to_string(),
                        &udp_count.to_string(),
                    ],
                ))
                .size(11.5)
                .color(pal.text_dim),
            );
        });
    });
    ui.add_space(4.0);

    // Combine live rows + recently closed rows
    let q = crate::search::Query::new(&app.search);
    struct Entry<'a> {
        conn: &'a SystemConnection,
        proc_name: String,
        is_new: bool,
        is_closed: bool,
    }

    let mut entries: Vec<Entry<'_>> =
        Vec::with_capacity(live_list.len() + app.sys_connections.recently_closed.len());
    for c in live_list {
        let k = key_of(c);
        entries.push(Entry {
            conn: c,
            proc_name: proc_names
                .get(&c.pid)
                .cloned()
                .unwrap_or_else(|| format!("PID {}", c.pid)),
            is_new: app.sys_connections.new_until.contains_key(&k),
            is_closed: false,
        });
    }
    for closed in &app.sys_connections.recently_closed {
        entries.push(Entry {
            conn: &closed.conn,
            proc_name: proc_names
                .get(&closed.conn.pid)
                .cloned()
                .unwrap_or_else(|| format!("PID {}", closed.conn.pid)),
            is_new: false,
            is_closed: true,
        });
    }

    entries.retain(|e| {
        let filter_ok = match app.sys_connections.filter {
            Filter::All => true,
            Filter::Established => e.conn.state == Some(TcpState::Established),
            Filter::Listening => e.conn.state == Some(TcpState::Listen),
            Filter::Udp => is_udp(e.conn.protocol),
        };
        if !filter_ok {
            return false;
        }
        if q.is_empty() {
            return true;
        }
        let pid_s = e.conn.pid.to_string();
        let local_s = e.conn.local.to_string();
        let remote_s = e.conn.remote.map_or_else(String::new, |r| r.to_string());
        let state_s = state_label(e.conn.state);
        q.matches_any([
            e.proc_name.as_str(),
            pid_s.as_str(),
            protocol_label(e.conn.protocol),
            local_s.as_str(),
            remote_s.as_str(),
            state_s.as_str(),
        ])
    });

    let sort = app.sys_connections.sort;
    entries.sort_by(|a, b| {
        let ord = match sort.column {
            0 => a
                .proc_name
                .to_ascii_lowercase()
                .cmp(&b.proc_name.to_ascii_lowercase()),
            1 => a.conn.pid.cmp(&b.conn.pid),
            2 => protocol_label(a.conn.protocol).cmp(protocol_label(b.conn.protocol)),
            3 => a.conn.local.to_string().cmp(&b.conn.local.to_string()),
            4 => a
                .conn
                .remote
                .map_or_else(String::new, |r| r.to_string())
                .cmp(&b.conn.remote.map_or_else(String::new, |r| r.to_string())),
            5 => state_label(a.conn.state).cmp(&state_label(b.conn.state)),
            _ => Ordering::Equal,
        };
        let ord = if sort.ascending { ord } else { ord.reverse() };
        ord.then_with(|| a.conn.pid.cmp(&b.conn.pid))
    });

    let cols = columns();
    let mut table = app.make_table(TABLE_ID, cols);
    let avail = tablekit::table_avail(ui);

    let mut action_jump_pid: Option<u32> = None;
    let mut action_close_conn: Option<(SocketAddr, SocketAddr)> = None;
    let mut action_kill_pid: Option<(u32, Option<i64>)> = None;

    let clicked = tablekit::scrolled_rows(
        TABLE_ID,
        ui,
        &pal,
        &mut table,
        avail,
        Some((sort.column, sort.ascending)),
        None,
        entries.len(),
        (!q.is_empty()).then_some(i18n::tr(K::NoMatches)),
        None,
        None,
        |ui, table, _avail, _content_w, range| {
            for ri in range {
                let e = &entries[ri];
                let k = key_of(e.conn);
                let selected = app.sys_connections.selected == Some(k);
                let (rect, resp) =
                    table.row(ui, &pal, selected, format!("{ri}:{:?}:{}", k, e.is_closed));

                if e.is_new && !selected {
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(40, 160, 80, 38),
                    );
                } else if e.is_closed && !selected {
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(190, 50, 50, 42),
                    );
                }

                table.text_cell(ui, rect, 0, &e.proc_name, &pal, false);
                inspector::num_cell(ui, table, rect, 1, &e.conn.pid.to_string(), &pal, false);
                table.text_cell(ui, rect, 2, protocol_label(e.conn.protocol), &pal, false);
                table.text_cell(ui, rect, 3, &e.conn.local.to_string(), &pal, false);
                let remote_str = e
                    .conn
                    .remote
                    .map_or_else(|| "—".to_string(), |r| r.to_string());
                table.text_cell(ui, rect, 4, &remote_str, &pal, e.conn.remote.is_none());
                table.text_cell(ui, rect, 5, &state_label(e.conn.state), &pal, e.is_closed);

                if resp.clicked() {
                    app.sys_connections.selected = Some(k);
                }

                let can_close = matches!(e.conn.protocol, ConnectionProtocol::Tcp)
                    && e.conn.remote.is_some()
                    && e.conn.state != Some(TcpState::Listen)
                    && !e.is_closed;
                let pid = e.conn.pid;
                let local = e.conn.local;
                let remote_opt = e.conn.remote;
                let copy_line = format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    e.proc_name,
                    pid,
                    protocol_label(e.conn.protocol),
                    local,
                    remote_str,
                    state_label(e.conn.state)
                );

                menu::context_menu(&resp, |ui| {
                    if can_close
                        && let Some(remote) = remote_opt
                        && menu::item(ui, i18n::tr(K::CloseTcpConnection)).clicked()
                    {
                        action_close_conn = Some((local, remote));
                        ui.close();
                    }
                    if menu::item(ui, i18n::tr(K::GoToDetails)).clicked() {
                        action_jump_pid = Some(pid);
                        ui.close();
                    }
                    if pid > 4 && menu::item(ui, i18n::tr(K::EndTask)).clicked() {
                        action_kill_pid = Some((pid, proc_epochs.get(&pid).copied().flatten()));
                        ui.close();
                    }
                    menu::separator(ui);
                    if menu::item(ui, i18n::tr(K::Copy)).clicked() {
                        ui.ctx().copy_text(copy_line.clone());
                        ui.close();
                    }
                });
            }
        },
    );

    if let Some(col) = clicked {
        if app.sys_connections.sort.column == col {
            app.sys_connections.sort.ascending = !app.sys_connections.sort.ascending;
        } else {
            app.sys_connections.sort = tablekit::SortState::new(col, true);
        }
    }
    app.persist_table(&table);

    if let Some((local, remote)) = action_close_conn {
        let actions = app.actions.clone();
        app.run_shell_action(&ctx, move || actions.close_tcp_connection(local, remote));
        app.sys_connections.request_refresh();
    }
    if let Some(pid) = action_jump_pid {
        let epoch = proc_epochs.get(&pid).copied().flatten();
        app.selection.select_single(ProcessIdentity {
            pid,
            start_epoch_s: epoch,
        });
        app.tab = Tab::Details;
        app.scroll_to_pid = Some(pid);
    }
    if let Some((pid, epoch)) = action_kill_pid {
        let actions = app.actions.clone();
        app.run_shell_action(&ctx, move || actions.kill_process(pid, epoch, false));
        app.sys_connections.request_refresh();
    }
}
