//! Lista de la API, para usarla desde otros programas.
use leptos::{html, prelude::*};
use leptos_router::components::A;
use siurell_shared::{Access, ENDPOINTS, Endpoint};
use wasm_bindgen::JsCast;
use web_sys::HtmlDocument;

use crate::store::use_store;

#[component]
pub fn Api() -> impl IntoView {
    let origin = location().origin().unwrap_or_default();
    view! {
        <section class="api">
            <h1 class="home-sr">"API"</h1>
            <p>
                "Everything another program can do with the dashboard. Requests and responses are JSON at "
                <code>{origin.clone()}</code> "."
            </p>
            <Machines origin=origin.clone() />
            <Group access=Access::Machine title="For your machines" origin=origin.clone()>
                "With a machine key, created in " <A href="/settings/access">"Settings, Access"</A>
                ". It can only touch that machine's services. "
                <a href="/registration.md" target="_blank" rel="external">"Guide with examples"</a>
            </Group>
            <Group access=Access::Admin title="To manage it" origin=origin.clone()>
                "While signed in. Changes also need the header " <code>"x-csrf-token"</code>
                ", with the value from " <code>"/api/v1/session"</code> "."
            </Group>
            <Group access=Access::Public title="Without a password" origin>
                "They don't reveal anything about your services."
            </Group>
        </section>
    }
}

/// Cómo se añade una máquina: con un prompt para Claude Code o a mano.
#[component]
fn Machines(origin: String) -> impl IntoView {
    let new = format!(
        "I want to add this machine to my dashboard: it should send its status and register its services.

Read the whole guide before you start: {origin}/registration.md
The dashboard address (SIURELL_URL) is {origin}

1. Check that this machine can reach the dashboard with: curl {origin}/healthz
2. Ask me to create the machine in the dashboard (Machines section) and its key (Settings, Access), and to save it myself in /etc/siurell.env. Don't ask me for it in the chat and don't show it.
3. Install the machine status script as the guide explains. Before enabling it, run it with --show and check that the data makes sense: processor, cores, memory, disks and temperature. If the machine has something important that it doesn't measure, such as a graphics card, suggest adding it with siurell-extra.
4. Find every service that runs here: the ones with a web page and also the ones that open no port, such as crawlers, bots, training runs or scheduled tasks. Show me a list with the name, the address each one would use and the data you would send, and wait for me to tell you which ones to register.
5. Register the ones I confirm. The ones with a web page, with the script and timer from the guide. The others, without a url and reporting from their own code at the end of each run.
6. Check that everything is enabled to start on its own and that the dashboard accepts the reports. When you finish, tell me what you installed, where it is and how to remove it.

Don't open ports, don't change the configuration of the services and ask me before restarting any of them."
    );
    let known = format!(
        "This machine already registers services in my dashboard, {origin}. I want it to send its own status too: processor per core, memory, disks, temperature and network.

Read the “Machine status” section of {origin}/registration.md

1. Use the key that is already in /etc/siurell.env. Don't show it. If it doesn't exist, ask me to create it and save it myself.
2. Install the script as the guide explains. Before enabling it, run it with --show and check that the data makes sense. If the machine has something important that it doesn't measure, such as a graphics card, suggest adding it with siurell-extra.
3. Enable it and check that it starts on its own and that the dashboard accepts the reports.

Don't touch the services that are already registered."
    );
    let find = format!(
        "This machine already sends its status to my dashboard, {origin}. I want it to also tell which services are running and how long they take to answer.

Read “What is running, and how long it takes to answer” in {origin}/registration.md

1. Download the script again from {origin}/agent.sh to /usr/local/bin/siurell-agent and restart siurell-agent. Use the key that is already in /etc/siurell.env and don't show it.
2. Run it with --services --show, as root, and show me what it finds.
3. Create and enable siurell-services as the guide explains, and check that it starts on its own and that the dashboard accepts the reports.

Don't register anything yourself: I'll choose in the dashboard. Don't restart or change any other service."
    );
    let steps = format!(
        "sudo curl -fsS {origin}/agent.sh -o /usr/local/bin/siurell-agent
sudo chmod 755 /usr/local/bin/siurell-agent
siurell-agent --show"
    );
    view! {
        <h2 id="maquinas">"Add a machine"</h2>
        <p class="api-about">
            "Press Add machine on the " <A href="/hosts">"Machines"</A> " page: over SSH, or pasting one command on it. It sends its "
            "status and tells which services it runs. If you would rather have an AI assistant do it, or want your "
            "own programs to report too, these prompts help."
        </p>
        <ul class="api-list" role="list">
            <li><details class="api-prompt">
                <summary>"Prompt for a new machine: status and services"</summary>
                <Copy text=new />
            </details></li>
            <li><details class="api-prompt">
                <summary>"Prompt for a machine that already registers services"</summary>
                <Copy text=known />
            </details></li>
            <li><details class="api-prompt">
                <summary>"Prompt to find what is running and time it"</summary>
                <Copy text=find />
            </details></li>
            <li><details class="api-prompt">
                <summary>"See what it sends"</summary>
                <div class="api-detail">
                    <p>"This shows it without sending anything:"</p>
                    <pre tabindex="0"><code>{steps}</code></pre>
                    <p>
                        "To keep it running you need the machine's key and a systemd service. Both are in the "
                        <a href="/registration.md" target="_blank" rel="external">"guide"</a> ". You can also "
                        <a href="/agent.sh" target="_blank" rel="external">"read the script"</a> "."
                    </p>
                </div>
            </details></li>
        </ul>
    }
}

/// Texto para copiar.
#[component]
fn Copy(text: String) -> impl IntoView {
    let store = use_store();
    let area = NodeRef::<html::Textarea>::new();
    // El portapapeles moderno solo funciona por https; esto también va por http.
    let copy = move |_| {
        let Some(area) = area.get_untracked() else { return };
        area.select();
        if document().unchecked_into::<HtmlDocument>().exec_command("copy").unwrap_or(false) {
            store.notify("Prompt copied");
        }
    };
    view! {
        <div class="api-copy">
            <button on:click=copy>"Copy"</button>
            <textarea node_ref=area readonly rows="14" aria-label="Prompt" prop:value=text></textarea>
        </div>
    }
}

#[component]
fn Group(access: Access, title: &'static str, origin: String, children: Children) -> impl IntoView {
    let list = ENDPOINTS.iter().filter(|e| e.access == access);
    view! {
        <h2>{title}</h2>
        <p class="api-about">{children()}</p>
        <ul class="api-list" role="list">
            {list.map(|e| view! { <li><Entry endpoint=e origin=origin.clone() /></li> }).collect_view()}
        </ul>
    }
}

#[component]
fn Entry(endpoint: &'static Endpoint, origin: String) -> impl IntoView {
    let e = endpoint;
    let example = (e.access == Access::Machine).then(|| {
        format!(
            "curl -X {} {origin}{} \\\n  -H \"Authorization: Bearer $SIURELL_TOKEN\" \\\n  -H 'Content-Type: application/json' \\\n  -d '{}'",
            e.method, e.path, e.body
        )
    });
    let body = (example.is_none() && !e.body.is_empty()).then(|| e.body.to_string());
    let can_open = e.method == "GET" && !e.path.contains('{');
    view! {
        <details>
            <summary>
                <span class=format!("api-method {}", e.method.to_lowercase())>{e.method}</span>
                <code>{e.path}</code>
                <span class="api-summary">{e.summary}</span>
            </summary>
            <div class="api-detail">
                {(!e.detail.is_empty()).then(|| view! { <p>{e.detail}</p> })}
                {example.or(body).map(|text| view! { <pre tabindex="0"><code>{text}</code></pre> })}
                {can_open.then(|| view! {
                    <p><a href=e.path target="_blank" rel="external">"See the response"</a></p>
                })}
            </div>
        </details>
    }
}
