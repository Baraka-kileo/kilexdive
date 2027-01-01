use super::*;

fn copyable_message(k: &Kit, lang: UiLanguage, meta: El, body: &str) -> (El, El) {
    // Share the displayed text so the copy action doesn't need to parse the trace again.
    let body = std::rc::Rc::<str>::from(body);
    let content = text(&body).w_full().wrap().selectable(true);
    let label = tr(lang, "Copy message");
    let copy = IconButton::new(&ICON_COPY)
        .control_size(ControlSize::Small)
        .side(24.)
        .skin(ButtonSkin::for_variant(k, ButtonVariant::GhostMuted))
        .label(label)
        .help(label)
        .on_press(move |s: &mut CompanionState| s.copy_text(&body, tr(lang, "message")))
        .build(k);
    (meta.child(copy), content)
}

pub(super) fn build_timeline_pane(s: &CompanionState, k: &Kit, stack: bool) -> El {
    let lang = s.lang();
    let selected = s
        .selected_run_id
        .as_deref()
        .and_then(|id| s.runs.iter().find(|r| r.run_id == id))
        .or_else(|| s.runs.last());

    let Some(run) = selected else { return el() };

    let run_id = run.run_id.clone();
    let json_id = run_id.clone();
    let state = i18n::run_status(lang, run.success);
    let is_latest = s.runs.last().is_some_and(|l| l.run_id == run.run_id);
    let shown_model = if is_latest && run.model != s.cfg_snapshot.model {
        i18n::model_with_next(lang, &sidebar_model_name(s, &run.model), &s.cfg_snapshot.model_display_name())
    } else {
        sidebar_model_name(s, &run.model)
    };
    let inset = if stack { 16. } else { 32. };
    let duration = run.total_ms.map(|ms| i18n::duration_secs_2_prefixed(lang, ms)).unwrap_or_default();
    let is_live = s.live_status.running
        && s.live_status.last_run_id.as_deref() == Some(run.run_id.as_str());
    let goal = if is_live { &s.live_status.goal } else { &run.goal };
    let description = col().grow(1.).shrink().min_w(0.).gap(9.)
        .child(text(goal.clone()).font(ui_style(lang, 24., 590.).lh(30.)).color(text_primary())
            .truncate().help(goal.clone()))
        .child(row().w_full().gap(8.).items_center()
            .child(if run.success == Some(true) {
                icon(&ICON_CHECK_CIRCLE, 16.).color(success_color())
            } else {
                row().gap(7.).items_center()
                    .child(el().size(7., 7.).radius(4.).fill(run_color(run.success)))
                    .child(text(state).font(ui_style(lang, 13., 500.)).color(run_color(run.success)))
            })
            .child(text(format!("·  {shown_model}{duration}")).truncate().grow(1.).shrink().min_w(0.)
                .font(ui_style(lang, 13., 430.)).color(text_dim())));
    let paused = (is_live && !s.live_status.paused_tasks.is_empty()).then(|| {
        let mut paused = col().w_full().max_w(360.).gap(2.);
        for task in &s.live_status.paused_tasks {
            let id = task.id;
            let cancel = IconButton::new(&ICON_WIN_CLOSE)
                .control_size(ControlSize::Small)
                .side(26.)
                .skin(ButtonSkin::for_variant(k, ButtonVariant::GhostMuted).icon(warning_color()))
                .label(i18n::cancel_paused_task_label(lang, &task.goal))
                .help(tr(lang, "Cancel paused task"))
                .on_press(move |s: &mut CompanionState| {
                    if let Some(deps) = &s.deps {
                        deps.harness.cancel_paused_task(id);
                        s.live_status = deps.harness.status();
                    }
                })
                .build(k)
                .key(format!("cancel-paused-{id}"));
            paused = paused.child(row().w_full().min_w(0.).gap(8.).items_center()
                .child(text(tr(lang, "Paused")).font(ui_style(lang, 13., 500.)).color(text_muted()))
                .child(text(task.goal.clone()).font(ui_style(lang, 13., 430.)).color(text_primary())
                    .grow(1.).shrink().min_w(0.).truncate().help(task.goal.clone()))
                .child(cancel));
        }
        paused
    });
    let actions = row().gap(5.).items_center().flex_wrap()
        .child(Button::new(tr(lang, if s.details { "Summary" } else { "Details" }))
            .variant(ButtonVariant::Neutral).on_press(|s: &mut CompanionState| s.details = !s.details).build(k).key("details"))
        .child(Button::new(tr(lang, "Copy run")).help(tr(lang, "Copy run as Markdown")).icon(&ICON_COPY).variant(ButtonVariant::GhostMuted)
            .on_press(move |s: &mut CompanionState| {
                let lbl = tr(s.lang(), "Markdown");
                if let Some(r) = s.runs.iter().find(|r| r.run_id == run_id) { s.copy_text(&r.to_markdown(), lbl); }
            }).build(k).key("copy-md"))
        .child(Button::new(tr(lang, "Copy data")).help(tr(lang, "Copy run as JSON")).variant(ButtonVariant::GhostMuted)
            .on_press(move |s: &mut CompanionState| {
                let lbl = tr(s.lang(), "run data");
                if let Some(r) = s.runs.iter().find(|r| r.run_id == json_id) { s.copy_text(&r.to_json_pretty(), lbl); }
            }).build(k).key("copy-json"));

    let header = if stack {
        col().gap(12.).child(description.w_full()).children(paused).child(actions.w_full())
    } else {
        col().gap(7.)
            .child(row().w_full().gap(16.).items_center().child(description).child(actions))
            .children(paused)
    }.w_full().px(inset).pt(14.).pb(22.);

    let mut feed = col().w_full().px(inset).pb(18.).gap(if s.details { 12. } else { 14. });
    if run.events.is_empty() && !is_live {
        if let Some(summary) = run.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let fill = if run.success == Some(false) {
                bad().alpha(0.12)
            } else {
                bg_surface()
            };
            let meta = if run.success == Some(true) {
                row().gap(7.).items_center()
                    .child(icon(&ICON_CHECK_CIRCLE, 15.).color(success_color()))
            } else {
                row().gap(7.).items_center()
                    .child(text(state).font(ui_style(lang, 12., 500.)).color(run_color(run.success)))
            };
            let (meta, body) = copyable_message(k, lang, meta, summary);
            feed = feed.child(
                row().key("restored-run-summary").w_full().justify_start()
                    .child(col().max_w(640.).shrink().gap(5.).items_start()
                        .child(meta)
                        .child(col().w_full().max_w(640.).px(15.).py(10.).radius(18.)
                            .fill(fill).border(1., border_subtle())
                            .child(body
                                .font(ui_style(lang, 14.5, 430.).lh(21.)).color(text_primary())))),
            );
        }
        let note = i18n::restored_run_note(lang, run.command_count());
        feed = feed.child(
            row().key("restored-run-note").w_full().justify_start()
                .child(
                    text(note)
                        .w_full()
                        .wrap()
                        .font(ui_style(lang, 12.5, 430.).lh(18.))
                        .color(text_dim()),
                ),
        );
    }
    // Chat order: oldest at the top, latest at the bottom.
    for (idx, ev) in run.events.iter().enumerate() {
        if !s.details {
            // Thinking and tool calls are compact toggles, not bubbles.
            if matches!(ev.kind, TraceEventKind::ModelThought | TraceEventKind::ToolCall) {
                if ev.kind == TraceEventKind::ModelThought && ev.title != "Plan Thought" { continue; }
                let is_thought = ev.kind == TraceEventKind::ModelThought;
                let tool = ev.title.strip_prefix("Tool: " ).unwrap_or(&ev.title);
                let args = ev.tool_args.as_ref()
                    .map(|a| serde_json::to_string(a).unwrap_or_default())
                    .unwrap_or_default();
                let args = if args == "{}" || args == "null" { String::new() } else { args };
                let title = if is_thought { tr(lang, "Thinking").to_string() } else { tool.to_string() };
                let detail = if is_thought { ev.content.trim().to_string() } else { args };
                let open = s.open_trace.as_deref() == Some(ev.id.as_str());
                let event_id = ev.id.clone();
                let mut head = row()
                    .key(format!("trace-toggle-{}", ev.id))
                    .role("button")
                    .label(if is_thought { tr(lang, "Thinking").to_string() } else { i18n::tool_label(lang, tool) })
                    .px(0.).py(5.).gap(7.).items_center().radius(8.)
                    .hover(text_primary().alpha(0.05))
                    .on_press(move |s: &mut CompanionState| {
                        s.open_trace = if s.open_trace.as_deref() == Some(event_id.as_str()) {
                            None
                        } else {
                            Some(event_id.clone())
                        };
                    })
                    .child(icon(if is_thought { &ICON_THOUGHT } else { &ICON_TOOL }, 14.).color(timing_color()))
                    .child(text(title).font(ui_style(lang, 12.5, 430.)).color(text_dim()))
                    .child(icon(if open { &ICON_CHEVRON_DOWN } else { &ICON_NEXT }, 12.).color(timing_color()));
                if let Some(ms) = ev.duration_ms {
                    head = head.child(text(format!("{ms}ms")).font(inter_style(10.5, 400.)).color(timing_color()));
                }
                let mut block = col().w_full().gap(1.).child(head);
                if open && !detail.is_empty() {
                    let info = text(detail)
                        .w_full()
                        .wrap()
                        .font(ui_style(lang, 12.5, 400.).lh(18.))
                        .color(text_muted());
                    block = block.child(row().pl(27.).w_full().child(info));
                }
                feed = feed.child(
                    row().key(format!("event-{}", ev.id)).w_full().justify_start().child(block),
                );
                continue;
            }
            let (label, body, mine) = match ev.kind {
                TraceEventKind::RunStarted => (tr(lang, "You"), ev.content.trim_start_matches("Goal: "), true),
                TraceEventKind::WordSteer => (tr(lang, "You"), ev.content.split(" | New:").next()
                    .unwrap_or_default().trim_start_matches("Full: ").trim_matches('"'), true),
                TraceEventKind::ContextHandoff => (tr(lang, "Handoff"), ev.content.as_str(), false),
                TraceEventKind::ToolResult => (tr(lang, "Action"), ev.content.as_str(), false),
                TraceEventKind::Error => (tr(lang, "Error"), ev.content.as_str(), false),
                TraceEventKind::RunCompleted => (tr(lang, "Done"), ev.content.as_str(), false),
                TraceEventKind::RunCancelled => (tr(lang, "Stopped"), ev.content.as_str(), false),
                _ => continue,
            };
            if body.trim().is_empty() { continue; }
            let tone = match ev.kind {
                TraceEventKind::RunCompleted => success_color(),
                TraceEventKind::RunCancelled | TraceEventKind::Error => warning_color(),
                TraceEventKind::ModelThought | TraceEventKind::ToolCall => text_dim(),
                TraceEventKind::RunStarted | TraceEventKind::WordSteer => link(),
                _ => text_muted(),
            };
            let mut meta = row().gap(7.).items_center();
            meta = if ev.kind == TraceEventKind::RunCompleted {
                meta.child(icon(&ICON_CHECK_CIRCLE, 15.).color(success_color()))
            } else {
                meta.child(text(label).font(ui_style(lang, 12., 500.)).color(tone))
            };
            if let Some(ms) = ev.duration_ms {
                meta = meta.child(text(format!("{ms}ms")).font(inter_style(10.5, 400.)).color(timing_color()));
            }
            let (meta, body) = copyable_message(k, lang, meta, body);
            if mine {
                let fill = accent();
                feed = feed.child(
                    row().key(format!("event-{}", ev.id)).w_full().justify_end()
                        .child(col().max_w(520.).shrink().gap(5.).items_end()
                            .child(meta)
                            .child(col().w_full().max_w(520.).px(15.).py(10.).radius(18.).fill(fill)
                                .child(body.selection_color(Color::srgb(0x000000).alpha(0.32))
                                    .font(ui_style(lang, 14.5, 420.).lh(21.)).color(on_accent())))),
                );
            } else {
                let fill = if matches!(ev.kind, TraceEventKind::RunCancelled | TraceEventKind::Error) {
                    bad().alpha(0.12)
                } else {
                    bg_surface()
                };
                feed = feed.child(
                    row().key(format!("event-{}", ev.id)).w_full().justify_start()
                        .child(col().max_w(640.).shrink().gap(5.).items_start()
                            .child(meta)
                            .child(col().w_full().max_w(640.).px(15.).py(10.).radius(18.)
                                .fill(fill).border(1., border_subtle())
                                .child(body
                                    .font(ui_style(lang, 14.5, 430.).lh(21.)).color(text_primary())))),
                );
            }
            continue;
        }
        let (tone, tag_en) = match ev.kind {
            TraceEventKind::RunStarted => (link(), "Prompt"),
            TraceEventKind::ContextHandoff => (text_primary(), "Handoff"),
            TraceEventKind::ReadinessCheck => (text_muted(), "Ready"),
            TraceEventKind::LocalDecision => (text_primary(), "Local"),
            TraceEventKind::WordSteer | TraceEventKind::UserUtterance => (link(), "Voice or text"),
            TraceEventKind::DomChangeSteer => (text_primary(), "Screen change"),
            TraceEventKind::DomSnapshot => (text_muted(), "Screen snapshot"),
            TraceEventKind::ModelThought => (text_dim(), "Thought"),
            TraceEventKind::StreamAction => (text_primary(), "Stream"),
            TraceEventKind::ToolCall => (text_dim(), "Tool call"),
            TraceEventKind::ToolResult => (text_primary(), "Result"),
            TraceEventKind::Verification => (text_primary(), "Verification"),
            TraceEventKind::LensSelection => (text_primary(), "Lens"),
            TraceEventKind::Error => (warning_color(), "Error"),
            TraceEventKind::RunCompleted => (success_color(), "Completed"),
            TraceEventKind::RunCancelled => (warning_color(), "Cancelled"),
            _ => (text_muted(), "Info"),
        };
        let tag = tr(lang, tag_en);
        let mine = matches!(
            ev.kind,
            TraceEventKind::RunStarted | TraceEventKind::WordSteer | TraceEventKind::UserUtterance
        );
        let event_id = ev.id.clone();
        let copy_lbl = i18n::step_copy_label(lang, ev.step, tag);
        let time_str = ev.timestamp.format("%H:%M:%S%.3f").to_string();

        let mut meta = row().gap(7.).items_center().flex_wrap()
            .child(text(i18n::step_tag(lang, ev.step, tag)).font(ui_style(lang, 12., 500.)).color(tone));
        if let Some(ms) = ev.duration_ms {
            meta = meta.child(text(format!("{ms}ms")).font(inter_style(10.5, 400.)).color(timing_color()));
        }
        meta = meta
            .child(text(time_str).font(inter_style(10.5, 400.)).color(timing_color()))
            .child(
                Button::new(tr(lang, "Copy"))
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut CompanionState| {
                        if let Some(ev) = s.runs.iter().flat_map(|r| &r.events).find(|e| e.id == event_id) {
                            s.copy_text(&ev.to_markdown(), &copy_lbl);
                        }
                    })
                    .build(k)
                    .key(format!("copy-ev-{idx}")),
            );

        let mut body = col().w_full().gap(8.);
        if !ev.title.is_empty() {
            body = body.child(
                text(ev.title.clone()).w_full().wrap()
                    .font(inter_style(13.5, 520.).lh(18.)).color(text_primary())
                    .help(ev.title.clone()),
            );
        }
        if let Some(ref args) = ev.tool_args {
            let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
            body = body.child(code_block(&pretty, text_primary()));
        }
        if !ev.content.trim().is_empty() {
            let is_code = matches!(
                ev.kind,
                TraceEventKind::DomSnapshot | TraceEventKind::DomChangeSteer
            );
            if is_code {
                body = body.child(code_block(ev.content.trim(), text_muted()));
            } else {
                body = body.child(
                    text(ev.content.trim().to_string()).w_full().wrap()
                        .font(inter_style(14., 420.).lh(20.))
                        .color(text_primary().alpha(0.9)),
                );
            }
        }

        if mine {
            let fill = accent().alpha(0.14);
            feed = feed.child(
                row().key(format!("ev-card-{}", ev.id)).w_full().justify_end()
                    .child(col().max_w(520.).shrink().gap(5.).items_end()
                        .child(meta)
                        .child(col().w_full().max_w(520.).px(15.).py(11.).radius(18.).fill(fill)
                            .child(body))),
            );
        } else {
            let fill = if matches!(ev.kind, TraceEventKind::RunCancelled | TraceEventKind::Error) {
                bad().alpha(0.12)
            } else {
                bg_surface()
            };
            feed = feed.child(
                row().key(format!("ev-card-{}", ev.id)).w_full().justify_start()
                    .child(col().max_w(640.).shrink().gap(5.).items_start()
                        .child(meta)
                        .child(col().w_full().max_w(640.).px(15.).py(11.).radius(18.)
                            .fill(fill).border(1., border_subtle())
                            .child(body))),
            );
        }
    }

    let feed_key = format!("feed-{}-{}", run.run_id, s.details);
    let thumb_h = s.chat_thumb_h.clone();
    let thumb_y = s.chat_thumb_y.clone();
    let (h_upd, y_upd) = (thumb_h.clone(), thumb_y.clone());
    let scroller = feed
        .key(feed_key.clone())
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .clip_rounded(0.)
        .on_scroll_offset(move |pos: rune::ScrollPos| {
            let viewport = pos.viewport[1];
            let max = pos.max[1];
            if max > 0.0 && viewport > 0.0 {
                let track = (viewport - 16.0).max(1.0);
                let h = (track * viewport / (viewport + max)).clamp(28.0, track);
                let frac = (pos.offset[1] / max).clamp(0.0, 1.0);
                h_upd.set(h);
                y_upd.set([0.0, frac * (track - h)]);
            } else {
                h_upd.set(0.0);
                y_upd.set([0.0, 0.0]);
            }
        })
        .on_far_from_bottom_if(80.0, None, |s: &mut CompanionState, far| {
            if s.chat_far == far {
                false
            } else {
                s.chat_far = far;
                true
            }
        });
    let thumb = el()
        .key("chat-scrollbar-thumb")
        .pin(None, Some(8.), Some(5.), None)
        .w(6.)
        .h(32.)
        .radius(3.)
        .fill(border_strong())
        .live_height(&thumb_h)
        .live_offset(&thumb_y);
    let mut viewport = col().w_full().grow(1.0).shrink().min_h(0.0).child(scroller).child(thumb);
    if s.chat_far {
        let target = feed_key.clone();
        viewport = viewport.child(
            row().key("chat-bottom-wrap").pin(Some(0.), None, Some(0.), Some(16.))
                .w_full().justify_center()
                .child(
                    row().key("chat-bottom-btn").role("button").label(tr(lang, "Go to latest"))
                        .help(tr(lang, "Go to latest"))
                        .w(36.).h(36.).center().radius(18.)
                        .fill(bg_elevated()).hover(bg_hover())
                        .border(1., border_strong())
                        .shadow(4., 14., bg_void().alpha(0.5))
                        .on_press(move |_: &mut CompanionState, tx: &mut Tx| {
                            tx.scroll_to_bottom(target.clone());
                        })
                        .child(icon(&ICON_CHEVRON_DOWN, 16.).color(text_primary())),
                ),
        );
    }
    col()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .w_full()
        .child(header)
        .child(viewport)
}
