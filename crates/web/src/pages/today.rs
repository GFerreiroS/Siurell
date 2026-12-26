//! Elegir la ciudad del tiempo: lo usan la pestaña de inicio y Ajustes.
use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use siurell_shared::{Place, Today};

use crate::{store::use_store, ui::TextField};

#[component]
pub fn PlaceForm(
    /// Ya está guardada.
    done: Callback<()>,
) -> impl IntoView {
    let store = use_store();
    let query = RwSignal::new(String::new());
    let found = RwSignal::new(None::<Vec<Place>>);
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let search = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let text = String::from(js_sys::encode_uri_component(query.get_untracked().trim()));
            match store.get::<Vec<Place>>(&format!("/places?q={text}")).await {
                Ok(places) => drop(found.try_set(Some(places))),
                Err(err) => drop(error.try_set(Some(err.message))),
            }
            busy.try_set(false);
        });
    };
    let choose = move |place: Place| {
        busy.set(true);
        spawn_local(async move {
            match store.put::<()>("/weather", &place).await {
                Ok(()) => {
                    found.try_set(None);
                    query.try_set(String::new());
                    done.run(());
                }
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
        });
    };
    view! {
        <form class="line-form" on:submit=search aria-live="polite">
            <TextField label="City" value=query error required=true />
            <button disabled=busy>"Search"</button>
            {move || found.get().map(|places| if places.is_empty() {
                view! { <p class="note">"No city with that name. Check the spelling."</p> }.into_any()
            } else {
                let places = places.into_iter().map(|place| {
                    let (name, region) = (place.name.clone(), place.region.clone());
                    view! {
                        <li><button type="button" class="quiet" disabled=busy on:click=move |_| choose(place.clone())>
                            <strong>{name}</strong><span>{region}</span>
                        </button></li>
                    }
                });
                view! { <ul class="places" role="list">{places.collect_view()}</ul> }.into_any()
            })}
        </form>
    }
}

/// Lo mismo en Ajustes, con la que ya hay.
#[component]
pub fn WeatherSection() -> impl IntoView {
    let store = use_store();
    let today = RwSignal::new(store.last::<Today>("/today"));
    let load = Callback::new(move |()| {
        spawn_local(async move {
            match store.get("/today").await {
                Ok(new) => drop(today.try_set(Some(new))),
                Err(err) => store.notify_error(&err),
            }
        });
    });
    load.run(());
    let remove = move |_| {
        spawn_local(async move {
            if let Err(err) = store.delete("/weather").await {
                store.notify_error(&err);
            }
            load.run(());
        });
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Weather"</h2>
                <p>"The city that the Home tab shows."</p>
            </div>
            <div>
                {move || today.get().map(|today| match today.place {
                    Some(place) => view! {
                        <ul class="settings-tokens" role="list"><li>
                            <div><strong>{place.name}</strong><p>{place.region}</p></div>
                            <button class="quiet danger" on:click=remove>"Remove"</button>
                        </li></ul>
                    }.into_any(),
                    None => view! { <PlaceForm done=load /> }.into_any(),
                })}
            </div>
        </section>
    }
}
