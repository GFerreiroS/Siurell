//! Elegir qué datos enseña la tarjeta de un servicio y cuándo se ponen de color.
use leptos::{prelude::*, task::spawn_local};
use siurell_shared::{CardField, MAX_CARD, Service, ServicePatch};

use super::{logic::Key, save};
use crate::{pages::info::Now, store::use_store};

/// Un dato que se puede elegir, con lo que se está escribiendo.
#[derive(Clone)]
struct Choice {
    name: String,
    label: String,
    /// Solo un número puede cambiar de color.
    number: bool,
    on: RwSignal<bool>,
    below: RwSignal<bool>,
    warn: RwSignal<String>,
    bad: RwSignal<String>,
}

impl Choice {
    fn read(&self) -> Option<CardField> {
        let limit = |text: RwSignal<String>| text.get_untracked().trim().replace(',', ".").parse().ok();
        self.on.get_untracked().then(|| CardField {
            name: self.name.clone(),
            below: self.below.get_untracked(),
            warn: limit(self.warn),
            bad: limit(self.bad),
        })
    }
}

#[component]
pub fn CardEditor(key: Key, service: Memo<Service>) -> impl IntoView {
    let store = use_store();
    let now = expect_context::<Now>();
    let busy = RwSignal::new(false);
    let key = StoredValue::new(key);
    // Solo se rehace si llegan datos nuevos o se guarda: un aviso del servicio no borra lo que se escribe.
    let source = Memo::new(move |_| {
        service.with(|s| (s.info.as_ref().map(|i| now.choices(i)).unwrap_or_default(), s.card.clone()))
    });
    let send = move |card: Option<Vec<CardField>>| {
        busy.set(true);
        spawn_local(async move {
            let patch = ServicePatch { card: Some(card), ..Default::default() };
            if save(store, &key.get_value(), &patch).await {
                store.notify("Card saved");
            }
            busy.try_set(false);
        });
    };

    view! {
        <details class="card-editor">
            <summary>"Choose what the card shows"</summary>
            {move || {
                let (fields, card) = source.get();
                let custom = card.is_some();
                let choices: Vec<_> = fields.into_iter().map(|field| {
                    let chosen = card.as_ref().and_then(|c| c.iter().find(|c| c.name == field.key)).cloned();
                    let on = if custom { chosen.is_some() } else { field.first };
                    let chosen = chosen.unwrap_or_default();
                    let text = |limit: Option<f64>| RwSignal::new(limit.map(|l| l.to_string()).unwrap_or_default());
                    Choice {
                        name: field.key, label: field.label, number: field.number, on: RwSignal::new(on),
                        below: RwSignal::new(chosen.below), warn: text(chosen.warn), bad: text(chosen.bad),
                    }
                }).collect();
                let all = StoredValue::new(choices.clone());
                let full = Memo::new(move |_| all.with_value(|all| all.iter().filter(|c| c.on.get()).count()) >= MAX_CARD);
                view! {
                    {choices.into_iter().map(|choice| view! { <Line choice full /> }).collect_view()}
                    <p class="note">{format!("Up to {MAX_CARD}. A value with limits is green until it reaches them. For “71 / 3070 GB”, the limit is the percentage.")}</p>
                    <div class="actions">
                        <button disabled=busy on:click=move |_| {
                            send(Some(all.with_value(|all| all.iter().filter_map(Choice::read).collect())));
                        }>"Save card"</button>
                        {custom.then(|| view! {
                            <button class="quiet" disabled=busy on:click=move |_| send(None)>"Back to automatic"</button>
                        })}
                    </div>
                }
            }}
        </details>
    }
}

#[component]
fn Line(choice: Choice, full: Memo<bool>) -> impl IntoView {
    let Choice { label, number, on, below, warn, bad, .. } = choice;
    let limit = move |name: &'static str, value: RwSignal<String>| {
        view! { <label>{name}<input type="text" inputmode="decimal" autocomplete="off" bind:value=value /></label> }
    };
    view! {
        <label class="check">
            <input type="checkbox" disabled=move || !on.get() && full.get() bind:checked=on />{label}
        </label>
        <Show when=move || number && on.get()>
            <div class="card-limits">
                <label>"Color when it goes"
                    <select on:change:target=move |ev| below.set(ev.target().value() == "below")>
                        <option value="above" prop:selected=move || !below.get()>"above"</option>
                        <option value="below" prop:selected=below>"below"</option>
                    </select>
                </label>
                {limit("Yellow", warn)}
                {limit("Red", bad)}
            </div>
        </Show>
    }
}
