//! Repositorios de GitHub que se siguen.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{
    ev::SubmitEvent,
    prelude::*,
    task::{spawn_local, spawn_local_scoped_with_cancellation},
};
use siurell_shared::{Link, Repository, RepositoryAdd};

use super::info::{InfoPanel, Now};
use crate::{
    store::use_store,
    ui::{Confirm, TextField},
};

const REFRESH: Duration = Duration::from_secs(60);

#[component]
pub fn GitHub() -> impl IntoView {
    let store = use_store();
    provide_context(Now::start());
    let list = RwSignal::new(store.last::<Vec<Repository>>("/repositories"));
    let error = RwSignal::new(None::<String>);
    let load = move || async move {
        match store.get::<Vec<Repository>>("/repositories").await {
            Ok(new) => {
                error.try_set(None);
                list.try_set(Some(new));
            }
            Err(err) => drop(error.try_set(Some(err.message))),
        }
    };
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                load().await;
            }
            sleep(REFRESH).await;
        }
    });

    let name = RwSignal::new(String::new());
    let wrong = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let add = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() || name.with_untracked(|name| name.trim().is_empty()) {
            return;
        }
        busy.set(true);
        wrong.set(None);
        spawn_local(async move {
            let body = RepositoryAdd { repository: name.get_untracked() };
            let result = store.post::<Repository>("/repositories", &body).await;
            busy.try_set(false);
            match result {
                Ok(new) => {
                    name.try_set(String::new());
                    store.notify(format!("Following {}", new.full_name));
                    load().await;
                }
                Err(err) => drop(wrong.try_set(Some(err.message))),
            }
        });
    };

    let removing = RwSignal::new(String::new());
    let confirm = RwSignal::new(false);
    let remove = move |()| {
        spawn_local(async move {
            match store.delete(&format!("/repositories/{}", removing.get_untracked())).await {
                Ok(()) => store.notify("Repository removed"),
                Err(err) => store.notify_error(&err),
            }
            load().await;
        });
    };
    let names = Memo::new(move |_| {
        list.with(|list| list.iter().flatten().map(|r| r.full_name.clone()).collect::<Vec<_>>())
    });
    let ask = move |name: String| {
        removing.set(name);
        confirm.set(true);
    };

    view! {
        <h1 class="home-sr">"GitHub"</h1>
        {move || error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> })}
        <Show when=move || list.with(Option::is_none) && error.with(Option::is_none)>
            <p role="status">"Loading…"</p>
        </Show>
        <For each=move || names.get() key=Clone::clone let:name>
            <Card name list on_remove=ask />
        </For>
        <Show when=move || list.with(Option::is_some)>
            <form class="github-add" on:submit=add aria-live="polite">
                <TextField label="Follow a repository" value=name placeholder="owner/repository" error=wrong
                    hint="Public repositories only. Its web address works too." />
                <button disabled=busy>{move || if busy.get() { "Looking…" } else { "Follow" }}</button>
            </form>
        </Show>
        <Confirm open=confirm action="Remove" on_confirm=remove
            title=Signal::derive(move || format!("Remove {}", removing.get()))
            message="Its history and its activity are deleted from the dashboard. Nothing changes on GitHub." />
    }
}

#[component]
fn Card(
    name: String,
    list: RwSignal<Option<Vec<Repository>>>,
    #[prop(into)] on_remove: Callback<String>,
) -> impl IntoView {
    let now = expect_context::<Now>();
    let url = format!("https://github.com/{name}");
    let history = format!("/repositories/{name}/history");
    let label = format!("Remove {name}");
    let title = name.clone();
    let wanted = name.clone();
    let repository = Memo::new(move |_| {
        list.with(|list| list.iter().flatten().find(|r| r.full_name == wanted).cloned()).unwrap_or_default()
    });
    let info = Memo::new(move |_| repository.with(|r| Some(r.info.clone())));
    let external = |link: Link| {
        view! { <a href=link.url target="_blank" rel="noopener noreferrer">{link.name}</a> }
    };
    let failing = move || {
        let failing = repository.with(|r| r.failing.clone());
        (!failing.is_empty()).then(|| {
            let links = failing.into_iter().map(|link| view! { " " {external(link)} }).collect_view();
            view! { <p class="github-failing">"Build failing:" {links}</p> }
        })
    };
    let release = move || {
        let release = repository.with(|r| r.release.clone());
        release.map(|r| external(Link { name: format!("Release {}", r.name), url: r.url }))
    };
    let more = [("Issues", "issues"), ("Pull requests", "pulls"), ("Builds", "actions")]
        .map(|(name, path)| external(Link { name: name.into(), url: format!("{url}/{path}") }));
    view! {
        <article class="github-card">
            <h2><a href=url.clone() target="_blank" rel="noopener noreferrer">{title}</a></h2>
            {move || repository.with(|r| r.description.clone()).map(|text| view! { <p>{text}</p> })}
            {failing}
            <InfoPanel history info />
            <nav class="github-links" aria-label=format!("{name} on GitHub")>{release}{more.collect_view()}</nav>
            <footer>
                <p>
                    {move || {
                        let checked = now.since(&repository.read().synced_at);
                        match repository.with(|r| r.error.clone()) {
                            Some(error) => view! {
                                <span class="form-error">{error}</span>{format!(" Data from {checked}.")}
                            }.into_any(),
                            None => format!("Checked {checked}").into_any(),
                        }
                    }}
                </p>
                <button class="bare" aria-label=label on:click=move |_| on_remove.run(name.clone())>"Remove"</button>
            </footer>
        </article>
    }
}
