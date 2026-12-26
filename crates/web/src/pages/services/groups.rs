//! Etiquetas y secciones: ponerlas a un servicio, y crearlas, cambiarles el nombre o quitarlas de todos a la vez.
use std::{collections::BTreeSet, sync::Arc};

use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use siurell_shared::{MAX_SECTION, MAX_TAG, Service, ServicePatch, split_tags};

use super::{
    change, find, host_name,
    logic::{Key, count, default_section, key},
    service_icon, set, with_services,
};
use crate::{
    icons::Icon,
    motion::rearrange,
    store::{Store, use_store},
    ui::{Modal, TextField},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Tag,
    Section,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Tag => "tag",
            Kind::Section => "section",
        }
    }

    fn has(self, service: &Service, name: &str) -> bool {
        match self {
            Kind::Tag => service.tags.iter().any(|tag| tag == name),
            Kind::Section => service.section.as_deref() == Some(name),
        }
    }

    /// Como lo guardará el servidor.
    fn clean(self, name: &str) -> String {
        match self {
            Kind::Tag => name.trim().to_lowercase(),
            Kind::Section => name.trim().to_string(),
        }
    }

    /// Los que hay, por orden alfabético, y cuántos servicios tiene cada uno. Reactivo.
    pub fn all(self, store: Store) -> Vec<(String, usize)> {
        with_services(store, |services| {
            let services: Vec<_> = services.filter(|s| !s.archived).collect();
            let names: BTreeSet<_> = match self {
                Kind::Tag => services.iter().flat_map(|s| s.tags.iter().cloned()).collect(),
                Kind::Section => services.iter().filter_map(|s| s.section.clone()).collect(),
            };
            names
                .into_iter()
                .map(|name| {
                    let n = services.iter().filter(|s| self.has(s, &name)).count();
                    (name, n)
                })
                .collect()
        })
    }
}

/// Lo que hay que cambiar en un servicio para que `old` pase a llamarse `new` y esté, o no, en él.
fn regroup(
    kind: Kind,
    service: &Service,
    old: Option<&str>,
    new: &str,
    chosen: bool,
) -> Option<ServicePatch> {
    match kind {
        Kind::Tag => {
            let mut tags = service.tags.clone();
            // En su sitio, para que no salte al final al cambiarle el nombre.
            let place = tags.iter().position(|tag| Some(tag.as_str()) == old).unwrap_or(tags.len());
            tags.retain(|tag| Some(tag.as_str()) != old && tag != new);
            if chosen {
                tags.insert(place.min(tags.len()), new.into());
            }
            (tags != service.tags).then(|| ServicePatch { tags: Some(tags), ..Default::default() })
        }
        Kind::Section => {
            let here = |name: Option<&str>| name.is_some() && service.section.as_deref() == name;
            let section = match chosen {
                true if default_section(service) == new => None,
                true => Some(new.to_string()),
                false if here(old) || here(Some(new)) => None,
                false => return None,
            };
            (section != service.section)
                .then(|| ServicePatch { section: Some(section), ..Default::default() })
        }
    }
}

fn undo(service: &Service, kind: Kind) -> ServicePatch {
    match kind {
        Kind::Tag => ServicePatch { tags: Some(service.tags.clone()), ..Default::default() },
        Kind::Section => ServicePatch { section: Some(service.section.clone()), ..Default::default() },
    }
}

/// Uno a uno. Se para en el primero que falle, que ya habrá avisado.
async fn change_all(store: Store, patches: Vec<(Key, ServicePatch)>) -> bool {
    for (key, patch) in patches {
        if !change(store, key, patch).await {
            return false;
        }
    }
    true
}

/// Para crear o cambiar una etiqueta o una sección: su nombre y los servicios que la llevan.
#[component]
pub fn GroupEditor(
    kind: Kind,
    open: RwSignal<bool>,
    /// La que se cambia. `None`: una nueva.
    name: RwSignal<Option<String>>,
) -> impl IntoView {
    let title = move || match name.get() {
        Some(name) => format!("Edit “{name}”"),
        None => format!("New {}", kind.word()),
    };
    view! {
        <Modal open title=Signal::derive(title)><GroupForm kind open old=name.get_untracked() /></Modal>
    }
}

#[component]
fn GroupForm(kind: Kind, open: RwSignal<bool>, old: Option<String>) -> impl IntoView {
    let store = use_store();
    let name = RwSignal::new(old.clone().unwrap_or_default());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let is_new = old.is_none();
    let services: Vec<Service> = untrack(|| {
        with_services(store, |services| {
            // Los archivados también, si ya la llevan: si no, volvería al recuperarlos.
            let has = |s: &Service| old.as_deref().is_some_and(|old| kind.has(s, old));
            services.filter(|s| !s.archived || has(s)).cloned().collect()
        })
    });
    let rows: Vec<_> = services
        .into_iter()
        .map(|service| {
            let chosen = old.as_deref().is_some_and(|old| kind.has(&service, old));
            (service, RwSignal::new(chosen))
        })
        .collect();
    let list = rows
        .iter()
        .map(|(service, chosen)| {
            let (this, chosen) = (service.clone(), *chosen);
            let host = untrack(|| host_name(store, &key(service)));
            view! {
                <li><label class="check">
                    <input type="checkbox" bind:checked=chosen />
                    <span>{service_icon(Memo::new(move |_| this.clone()))}<span>{service.title().to_string()}<small>{host}</small></span></span>
                </label></li>
            }
        })
        .collect_view();
    let rows = StoredValue::new(rows);
    let old = StoredValue::new(old);

    let save = move |ev: SubmitEvent| {
        ev.prevent_default();
        let new = kind.clean(&name.read_untracked());
        let none = rows.with_value(|rows| !rows.iter().any(|(_, chosen)| chosen.get_untracked()));
        let long = new.chars().count() > if kind == Kind::Tag { MAX_TAG } else { MAX_SECTION };
        let problem = if new.is_empty() {
            Some("Enter a name.".into())
        } else if kind == Kind::Tag && new.contains(',') {
            Some("A tag can't have a comma.".into())
        } else if long {
            Some("That name is too long.".into())
        } else if none {
            Some(format!("Choose at least one service for this {}.", kind.word()))
        } else {
            None
        };
        let ok = problem.is_none();
        error.set(problem);
        if !ok || busy.get_untracked() {
            return;
        }
        let patches = rows.with_value(|rows| {
            let changes = rows.iter().filter_map(|(service, chosen)| {
                let patch = old
                    .with_value(|old| regroup(kind, service, old.as_deref(), &new, chosen.get_untracked()))?;
                Some((key(service), patch))
            });
            changes.collect::<Vec<_>>()
        });
        busy.set(true);
        spawn_local(async move {
            if change_all(store, patches).await {
                store.notify(format!("“{new}” saved"));
                open.set(false);
            }
            busy.try_set(false);
        });
    };
    let delete = move |_| {
        let Some(old) = old.get_value() else { return };
        let (patches, back): (Vec<_>, Vec<_>) = rows.with_value(|rows| {
            let changes = rows.iter().filter_map(|(service, _)| {
                let patch = regroup(kind, service, Some(&old), &old, false)?;
                Some(((key(service), patch), (key(service), undo(service, kind))))
            });
            changes.unzip()
        });
        open.set(false);
        spawn_local(async move {
            if change_all(store, patches).await {
                let undo = Arc::new(move || {
                    let back = back.clone();
                    spawn_local(async move {
                        let _ = change_all(store, back).await;
                    });
                });
                store.notify_undo(format!("“{old}” deleted"), undo);
            }
        });
    };
    view! {
        <form class="group-form" on:submit=save novalidate>
            <TextField label="Name" value=name error autofocus=is_new
                placeholder=if kind == Kind::Tag { "media" } else { "Home" } />
            <ul role="list" aria-label="Services">{list}</ul>
            <div class="actions">
                <button disabled=busy>{if is_new { "Create" } else { "Save" }}</button>
                <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
                {(!is_new).then(|| view! {
                    <button type="button" class="quiet danger" on:click=delete>{format!("Delete {}", kind.word())}</button>
                })}
            </div>
        </form>
    }
}

/// Todas las que hay, para Ajustes.
#[component]
pub fn GroupList(kind: Kind) -> impl IntoView {
    let store = use_store();
    let (open, name) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let edit = move |this: Option<String>| {
        name.set(this);
        open.set(true);
    };
    let all = Memo::new(move |_| kind.all(store));
    let row = move |(this, n): (String, usize)| {
        let label = format!("Edit {this}");
        let title = this.clone();
        view! {
            <li>
                <div><strong>{title}</strong><p>{count(n, "service", "services")}</p></div>
                <button class="quiet" aria-label=label on:click=move |_| edit(Some(this.clone()))>"Edit"</button>
            </li>
        }
    };
    view! {
        <div>
            <ul class="settings-tokens" role="list"><For each=move || all.get() key=Clone::clone children=row /></ul>
            <div class="actions">
                <button on:click=move |_| edit(None)>{format!("New {}", kind.word())}</button>
            </div>
            <GroupEditor kind open name />
        </div>
    }
}

/// Las etiquetas de un servicio: se marcan las que hay o se escribe una nueva.
#[component]
pub fn TagChooser(key: Key) -> impl IntoView {
    let store = use_store();
    let place = StoredValue::new(key);
    let own =
        Memo::new(move |_| place.with_value(|key| find(store, key)).map(|s| s.tags).unwrap_or_default());
    // Quitar la última no la hace desaparecer de la lista mientras se está eligiendo.
    let all = Memo::new(move |old: Option<&BTreeSet<String>>| {
        let now = Kind::Tag.all(store).into_iter().map(|(tag, _)| tag).chain(own.get());
        now.chain(old.into_iter().flatten().cloned()).collect::<BTreeSet<_>>()
    });
    let put = move |tags: Vec<String>| {
        let patch = ServicePatch { tags: Some(tags), ..Default::default() };
        set(store, place.get_value(), patch);
    };
    let toggle = move |tag: &str| {
        let mut tags = own.get_untracked();
        let before = tags.len();
        tags.retain(|own| own != tag);
        if tags.len() == before {
            tags.push(tag.into());
        }
        put(tags);
    };
    let add = move |text: String| {
        let mut tags = own.get_untracked();
        for tag in split_tags(&text) {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        put(tags);
    };
    let row = move |tag: String| {
        let (this, title) = (tag.clone(), format!("#{tag}"));
        view! {
            <button type="button" class="bare" aria-pressed=move || own.read().contains(&this).to_string()
                on:click=move |_| toggle(&tag)><span>{title}</span><Icon name="check" /></button>
        }
    };
    view! {
        <div class="chooser">
            <div class="chooser-list" role="group" aria-label="Tags">
                <For each=move || all.get() key=String::clone children=row />
            </div>
            <NewName label="New tag" max=MAX_TAG done=add />
        </div>
    }
}

/// La sección de un servicio.
#[component]
pub fn SectionChooser(
    key: Key,
    /// Ya está elegida.
    done: Callback<()>,
) -> impl IntoView {
    let store = use_store();
    let service = find(store, &key).unwrap_or_default();
    let usual = default_section(&service);
    let current = service.section.clone().unwrap_or_else(|| usual.into());
    let mut names: Vec<_> = Kind::Section.all(store).into_iter().map(|(name, _)| name).collect();
    names.retain(|name| name != usual);
    names.insert(0, usual.into());
    let key = StoredValue::new(key);
    let put = move |name: String| {
        let section = Some(name.trim().to_string()).filter(|name| name != usual && !name.is_empty());
        let patch = ServicePatch { section: Some(section), ..Default::default() };
        done.run(());
        let key = key.get_value();
        rearrange(move || set(store, key, patch));
    };
    let rows = names.into_iter().map(|name| {
        let (chosen, title) = (name == current, name.clone());
        view! {
            <button type="button" class="bare" aria-pressed=chosen.to_string()
                on:click=move |_| put(name.clone())><span>{title}</span><Icon name="check" /></button>
        }
    });
    view! {
        <div class="chooser">
            <div class="chooser-list" role="group" aria-label="Section">{rows.collect_view()}</div>
            <NewName label="New section" max=MAX_SECTION done=put />
        </div>
    }
}

/// Una línea para escribir un nombre nuevo.
#[component]
pub fn NewName(
    label: &'static str,
    max: usize,
    #[prop(optional)] value: String,
    done: impl Fn(String) + 'static,
) -> impl IntoView {
    let text = RwSignal::new(value);
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        let name = text.get_untracked().trim().to_string();
        if !name.is_empty() {
            text.set(String::new());
            done(name);
        }
    };
    view! {
        <form class="new-name" on:submit=submit>
            <input type="text" aria-label=label placeholder=label maxlength=max autocomplete="off" bind:value=text />
            <button class="round" aria-label="Save" title="Save" disabled=move || text.read().trim().is_empty()>
                <Icon name="check" />
            </button>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cambia_de_nombre_en_su_sitio() {
        let service = Service { tags: vec!["a".into(), "b".into(), "c".into()], ..Default::default() };
        let tags = |old, new, chosen| regroup(Kind::Tag, &service, old, new, chosen).and_then(|p| p.tags);
        assert_eq!(tags(Some("b"), "x", true).unwrap(), ["a", "x", "c"]);
        assert_eq!(tags(Some("b"), "b", false).unwrap(), ["a", "c"]);
        assert_eq!(tags(None, "x", true).unwrap(), ["a", "b", "c", "x"]);
        // Al llamarla como otra, se juntan.
        assert_eq!(tags(Some("c"), "a", true).unwrap(), ["b", "a"]);
        assert_eq!(tags(Some("b"), "b", true), None);
        assert_eq!(tags(None, "x", false), None);
    }

    #[test]
    fn la_seccion_de_siempre_no_se_apunta() {
        let service =
            |section: Option<&str>| Service { section: section.map(Into::into), ..Default::default() };
        let section = |s: &Service, old, new, chosen| {
            regroup(Kind::Section, s, old, new, chosen).and_then(|p| p.section)
        };
        assert_eq!(section(&service(None), None, "Casa", true), Some(Some("Casa".into())));
        assert_eq!(section(&service(None), None, "Casa", false), None);
        assert_eq!(section(&service(Some("Casa")), Some("Casa"), "Piso", true), Some(Some("Piso".into())));
        assert_eq!(section(&service(Some("Casa")), Some("Casa"), "Casa", false), Some(None));
        // Quien está en otra se queda.
        assert_eq!(section(&service(Some("Otra")), Some("Casa"), "Piso", false), None);
        assert_eq!(section(&service(Some("Casa")), Some("Casa"), "Background", true), Some(None));
    }
}
