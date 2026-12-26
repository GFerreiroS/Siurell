//! De dónde son los festivos del calendario.
use leptos::{prelude::*, task::spawn_local};
use siurell_shared::{HolidaySource, HolidaysFound, REGION_WITH_TOWNS, countries, regions};

use crate::{store::use_store, ui::unique_id};

#[component]
pub fn HolidaySection() -> impl IntoView {
    let store = use_store();
    let source = RwSignal::new(store.last::<HolidaySource>("/holidays"));
    let towns = RwSignal::new(Vec::<String>::new());
    let result = RwSignal::new(None::<Result<usize, String>>);
    let busy = RwSignal::new(false);
    spawn_local(async move {
        match store.get("/holidays").await {
            Ok(found) => drop(source.try_set(Some(found))),
            Err(err) => store.notify_error(&err),
        }
    });
    let region = Memo::new(move |_| source.with(|source| source.as_ref()?.region.clone()));
    Effect::new(move || {
        if region.get().as_deref() != Some(REGION_WITH_TOWNS) {
            return towns.set(Vec::new());
        }
        spawn_local(async move {
            if let Ok(found) = store.get(&format!("/holidays/towns?region={REGION_WITH_TOWNS}")).await {
                towns.try_set(found);
            }
        });
    });
    let save = move |change: fn(&mut HolidaySource, Option<String>), value: String| {
        let Some(old) = source.get_untracked().filter(|_| !busy.get_untracked()) else { return };
        let mut new = old.clone();
        change(&mut new, Some(value.trim().to_string()).filter(|value| !value.is_empty()));
        let new = new.tidy();
        if new == old {
            return;
        }
        source.set(Some(new.clone()));
        busy.set(true);
        spawn_local(async move {
            match store.put::<HolidaysFound>("/holidays", &new).await {
                Ok(found) => {
                    result.try_set(Some(found.error.map_or(Ok(found.days), Err)));
                }
                Err(err) => {
                    source.try_set(Some(old));
                    result.try_set(Some(Err(err.message)));
                }
            }
            busy.try_set(false);
        });
    };
    let choose = move |label: &'static str,
                       none: &'static str,
                       options: Vec<(String, String)>,
                       read: fn(&HolidaySource) -> &Option<String>,
                       change: fn(&mut HolidaySource, Option<String>)| {
        let id = unique_id("campo");
        let chosen = source.with(|source| source.as_ref().and_then(|source| read(source).clone()));
        let options = options.into_iter().map(|(value, name)| {
            let selected = chosen.as_ref() == Some(&value);
            view! { <option value=value selected=selected>{name}</option> }
        });
        view! {
            <div class="field">
                <label for=id.clone()>{label}</label>
                <select id=id disabled=busy on:change:target=move |ev| save(change, ev.target().value())>
                    <option value="">{none}</option>{options.collect_view()}
                </select>
            </div>
        }
    };
    let form = move || {
        let country = source.with(|source| source.as_ref().map(|source| source.country.clone()))?;
        let pair = |(value, name): (&str, &str)| (value.to_string(), name.to_string());
        let own = country.as_deref().map(regions).unwrap_or_default();
        Some(view! {
            {choose("Country", "None", countries().map(pair).collect(), |s| &s.country, |s, new| s.country = new)}
            {(!own.is_empty()).then(|| {
                choose("Region", "Only the ones of the whole country", own.into_iter().map(pair).collect(), |s| &s.region, |s, new| s.region = new)
            })}
            {move || towns.with(|towns| (!towns.is_empty()).then(|| {
                let towns = towns.iter().map(|town| (town.clone(), town.clone())).collect();
                choose("Town", "None", towns, |s| &s.town, |s, new| s.town = new)
            }))}
        })
    };
    let calendar = unique_id("campo");
    let address =
        move || source.with(|source| source.as_ref().and_then(|s| s.calendar.clone())).unwrap_or_default();
    let note = move || match (busy.get(), result.get()) {
        (true, _) => view! { <p class="note">"Looking for them…"</p> }.into_any(),
        (_, Some(Ok(days))) => {
            view! { <p class="note">{format!("{days} holidays this year and the next.")}</p> }.into_any()
        }
        (_, Some(Err(error))) => view! { <p class="form-error">{error}</p> }.into_any(),
        _ => ().into_any(),
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Holidays"</h2>
                <p>"The ones the calendar shows in red."</p>
            </div>
            <div>
                {form}
                <div class="field">
                    <label for=calendar.clone()>"Another calendar"</label>
                    <input id=calendar type="url" inputmode="url" autocomplete="off" placeholder="https://example.com/holidays.ics"
                        prop:value=address disabled=busy
                        on:change:target=move |ev| save(|s, new| s.calendar = new, ev.target().value()) />
                    <p class="note">"The address of an .ics file, for your town, a school or a country that isn't in the list."</p>
                </div>
                <div role="status">{note}</div>
            </div>
        </section>
    }
}
