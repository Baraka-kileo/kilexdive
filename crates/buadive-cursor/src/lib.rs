pub mod anchor;
pub mod annotate;
pub mod bubbles;
pub mod apps;
pub mod bubble;
mod caption;
pub mod carry;
pub mod camera;
pub mod clipboard;
pub mod cv_watch;
pub mod face;
mod hands;
pub mod input;
pub mod lens;
pub mod new_names;
pub mod notes;
pub mod overlay;
#[cfg(windows)]
mod panel;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod panel;
mod placement;
mod record;
pub mod recorder;
pub mod screenshot;
pub mod sketch;
pub mod som;
pub mod style;
pub mod typography;
mod window_shape;
pub use window_shape::{maximise_and_settle, window_shape, WindowShape};

pub use annotate::{leave_old_marks, marks_are_old, times_drawn, clear_marks, clear_screen_annotations, remove_screen_annotations, show_screen_annotations, AnnotationItem};
pub use apps::{shortcut_program, AppCatalog, FileEntry, InstalledApp};
pub use bubble::{
    bubble_answer, bubble_area, bubble_open, clear_bubbles, fits_bubble, hide_bubble, on_bubble_change, show_answer, show_bubble,
    show_guarded_bubble, Bubble, Near,
};
pub use caption::{answer_closed, answer_waits, clear_caption, drawing_of, read_aloud, reading_time, show_again, show_caption, stream_caption, user_speaks};
pub use clipboard::{
    clipboard_count, clipboard_give_back, clipboard_keep, clipboard_read, clipboard_write_files, clipboard_write_image_file, clipboard_write_image_rgba,
    clipboard_write_text, ClipboardContent,
};
pub use cv_watch::{
    capture_cv_frame, capture_cv_region, wait_for_visual_transition,
    wait_for_visual_transition_cancellable, CropFrameMeta, CvTransitionReport, FrameDelta,
    LumaFrame,
};
pub use hands::{button_down, typed_keys, untouched_for, writing_in_bar, Hands};
pub use input::{
    catmull_rom_resample, compute_eased_relative_steps, compute_relative_drag_steps,
    confirm_dialog_hwnd, cursor_pos, emergency_release_all_inputs, ensure_foreground_pointer_allowed,
    ensure_not_confirm_dialog, focus_window_by_hwnd, foreground_window_rect, generate_arc_points,
    generate_ellipse_points, generate_star_points, held_inputs_count, hold_key, hover_point, ignores_our_input,
    is_confirm_dialog_protected, is_synthetic_escape_active, manage_window_hwnd, mouse_click,
    mouse_drag, mouse_drag_cancellable, mouse_drag_drop, mouse_drag_ext, mouse_draw_strokes,
    mouse_scroll, relative_move, send_hotkey, set_confirm_dialog_hwnd, shell_covering,
    subdivide_polyline, type_unicode_text, BatchCursorScope, DragOptions, EaseCurve, MouseButton,
    WindowAction,
};
pub use lens::{
    classify_lens_stroke, DiveLensStore, LensGesture, LensMode, LensSelection, MonitorBinding,
};
pub use notes::{clear_notes, marks_follow_voice, show_guide, show_notes, Guiding, Note, Touch, MAX_NOTES, MAX_NOTE_WORDS, MAX_OVER};
pub use overlay::{pointer_position, show_pointer_sample, CursorAnimator, CursorState, Shape};
mod recycle;
pub mod slips;
mod sources;
pub use sources::set_sources;
pub use recycle::{find_binned, put_back, recycle_files, Binned};
pub use record::{record_layer, record_layer_gone};
pub use panel::active_monitor;
pub use screenshot::{
    capture_raw_bgra_frame, capture_screenshot, capture_screenshot_with_som, capture_snippet,
    capture_snippet_sized, RawBgraFrame, ScreenResolution, ScreenshotResult, ScreenshotScope,
    SnippetResult,
};
pub use som::{
    apply_set_of_mark, candidates_to_number_annotations, format_som_legend, stamp_set_of_mark_jpeg,
    stamp_set_of_mark_on_pixmap, SomCandidate, MAX_SOM_BADGES,
};
