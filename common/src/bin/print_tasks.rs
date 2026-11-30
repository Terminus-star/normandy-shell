//! Dev tool: prints the live task list through the backend that `tasks::open_default` selects. Read-only: it opens
//! one view with every filter off, prints the first list that arrives, closes the view and exits. It never invokes a
//! task action.
//!
//!     cargo run --release -p normandy-common --bin print_tasks

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use normandy_common::tasks::{self, registry, ViewOptions};

fn main() {
    match registry::list_globals() {
        Ok(globals) => {
            let wanted = ["org_kde_plasma_window_management", "zwlr_foreign_toplevel_manager_v1", "ext_foreign_toplevel_list_v1"];
            let seen: Vec<_> = globals.iter().filter(|g| wanted.contains(&g.interface.as_str())).map(|g| format!("{} v{}", g.interface, g.version)).collect();
            println!("registry: {} globals; window-management ones: {}", globals.len(), if seen.is_empty() { "none".into() } else { seen.join(", ") });
        }
        Err(e) => println!("registry: unreadable ({e})"),
    }
    let Some(source) = tasks::open_default() else {
        println!("backend: none");
        return;
    };
    println!("backend: {:?}", source.backend());
    let source = Rc::new(source);

    let main_loop = glib::MainLoop::new(None, false);
    let options = ViewOptions { filter_by_virtual_desktop: false, filter_by_activity: false, ..ViewOptions::default() };
    let printed = Rc::new(RefCell::new(false));
    {
        let (source2, main_loop2, printed2) = (Rc::clone(&source), main_loop.clone(), Rc::clone(&printed));
        source.subscribe(
            "print-tasks",
            &options,
            Rc::new(move || {
                if printed2.replace(true) {
                    return;
                }
                let list = source2.tasks("print-tasks");
                for (i, t) in list.iter().enumerate() {
                    let kind = if t.is_group { "group" } else if t.is_window { "window" } else if t.is_startup { "startup" } else { "launcher" };
                    let title: String = t.title.chars().take(20).collect();
                    println!(
                        "{i:2} {indent}{kind:<8} app_id={:<22} name={:<16} generic={:?} title={title:?} screen={} active={} min={} max={} full={} above={} attn={} jump={} icon={}{}",
                        t.app_id,
                        t.app_name,
                        t.generic_name,
                        t.screen,
                        t.is_active as u8,
                        t.is_minimized as u8,
                        t.is_maximized as u8,
                        t.is_fullscreen as u8,
                        t.is_keep_above as u8,
                        t.demands_attention as u8,
                        t.has_jump_actions as u8,
                        t.icon_name,
                        if t.icon_path.is_empty() { String::new() } else { format!(" icon_path={}", t.icon_path) },
                        indent = if t.parent.is_some() { "  " } else { "" },
                    );
                }
                println!("{} rows", list.len());
                main_loop2.quit();
            }),
        );
    }
    // give up if nothing arrives (service missing)
    let main_loop3 = main_loop.clone();
    glib::timeout_add_local_once(Duration::from_secs(3), move || {
        eprintln!("print_tasks: no task list within 3 s");
        main_loop3.quit();
    });
    main_loop.run();
    source.close_view("print-tasks");
    // let the CloseView call go out before the process ends
    let ctx = glib::MainContext::default();
    let until = std::time::Instant::now() + Duration::from_millis(100);
    while std::time::Instant::now() < until {
        ctx.iteration(false);
    }
}
