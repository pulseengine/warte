//! The owner's pages for workflow changes. Everything shown is what warte
//! computed from the bundle; nothing the agent wrote about the change.

use super::store::Item;
use crate::dashboard::fleet::esc;

pub fn page(body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Workflow changes</title><link rel=\"stylesheet\" href=\"dashboard.css\"><style>.wf-red{{color:#b42318;font-weight:600}}.wf-amber{{color:#9a6700}}.wf-diff{{white-space:pre;overflow-x:auto;font-size:12px;max-height:70vh}}table.wf td{{padding:2px 8px;vertical-align:top}}</style></head><body><main class=\"wf\"><h1>Workflow changes</h1>{body}</main>{JS}</body></html>"
    )
}

const JS: &str = r#"<script>
function b64u(buf){let s='';new Uint8Array(buf).forEach(b=>s+=String.fromCharCode(b));return btoa(s).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');}
function unb64u(s){s=s.replace(/-/g,'+').replace(/_/g,'/');while(s.length%4)s+='=';return Uint8Array.from(atob(s),c=>c.charCodeAt(0));}
async function wfPost(path,csrf,body){return fetch(path,{method:'POST',headers:{'Content-Type':'application/json','X-Warte-CSRF':csrf},body:JSON.stringify(body)});}
async function wfApprove(item,head,csrf){
  const out=document.getElementById('wf-out');out.textContent='';
  const r=await wfPost('api/workflow-changes/challenge',csrf,{item});
  if(!r.ok){out.textContent=await r.text();return;}
  const c=await r.json();
  if(!c.head.startsWith(head)){out.textContent='the change moved; reload';return;}
  let a;
  try{a=await navigator.credentials.get({publicKey:{challenge:unb64u(c.challenge),rpId:c.rp_id,userVerification:'required',timeout:60000,allowCredentials:c.allow.map(id=>({type:'public-key',id:unb64u(id)}))}});}
  catch(e){out.textContent='no approval: '+e.name;return;}
  const p=await wfPost('api/workflow-changes/approve',csrf,{item,head,credential_id:b64u(a.rawId),client_data_json:b64u(a.response.clientDataJSON),authenticator_data:b64u(a.response.authenticatorData),signature:b64u(a.response.signature)});
  out.textContent=p.ok?'approved':await p.text();
}
async function wfRefuse(item,csrf){
  const reason=document.getElementById('wf-reason').value||'no reason given';
  const p=await wfPost('api/workflow-changes/refuse',csrf,{item,reason});
  document.getElementById('wf-out').textContent=p.ok?'refused':await p.text();
}
async function wfEnrol(rp,user,csrf){
  const out=document.getElementById('wf-out');
  const ch=crypto.getRandomValues(new Uint8Array(32)),uid=crypto.getRandomValues(new Uint8Array(16));
  let c;
  try{c=await navigator.credentials.create({publicKey:{rp:{id:rp,name:'warte approvals'},user:{id:uid,name:user,displayName:user},challenge:ch,pubKeyCredParams:[{type:'public-key',alg:-7}],authenticatorSelection:{authenticatorAttachment:'cross-platform',userVerification:'required',residentKey:'discouraged'},attestation:'none',timeout:120000}});}
  catch(e){out.textContent='not created: '+e.name;return;}
  const p=await wfPost('api/workflow-changes/enrol',csrf,{credential_id:b64u(c.rawId),attestation_object:b64u(c.response.attestationObject)});
  out.textContent=await p.text();
}
</script>"#;

fn flags(delta: &str) -> String {
    let v: Vec<serde_json::Value> = serde_json::from_str(delta).unwrap_or_default();
    if v.is_empty() {
        return "<p>No flags.</p>".into();
    }
    let red = v.iter().filter(|f| f["level"] == "red").count();
    let mut s = format!("<p>{red} red of {} flags.</p><table class=\"wf\">", v.len());
    for f in &v {
        let level = f["level"].as_str().unwrap_or("info");
        s.push_str(&format!(
            "<tr><td class=\"wf-{l}\">{l}</td><td>{file}</td><td>{what}</td></tr>",
            l = esc(level),
            file = esc(f["file"].as_str().unwrap_or("")),
            what = esc(f["what"].as_str().unwrap_or(""))
        ));
    }
    s + "</table>"
}

pub fn item(it: &Item, csrf: &str) -> String {
    let short = &it.head_sha[..12.min(it.head_sha.len())];
    let mut s = format!(
        "<p><a href=\"workflow-changes\">All changes</a></p><h2>Change {id}: {repo}</h2><p>Commit <code>{sha}</code> on {branch} at <code>{base}</code>, from agent {agent}. State: <b>{state}</b>{reason}.</p>",
        id = it.id,
        repo = esc(&it.repo),
        sha = esc(&it.head_sha),
        branch = esc(&it.base_branch),
        base = esc(&it.base_sha[..12.min(it.base_sha.len())]),
        agent = esc(&it.agent),
        state = esc(&it.state),
        reason = it.reason.as_deref().map(|r| format!(" ({})", esc(r))).unwrap_or_default(),
    );
    s.push_str("<h3>What it changes</h3>");
    s.push_str(&flags(&it.delta));
    if it.state == super::store::SUBMITTED {
        s.push_str(&format!(
            "<p>Approving lets the push helper push exactly <code>{short}</code> to a new branch. warte merges it only after every required check on it passed and you approved the pull request on GitHub too. Approve with your phone or security key.</p><p><button onclick=\"wfApprove({id},'{short}','{csrf}')\">Approve {short}</button> <input id=\"wf-reason\" placeholder=\"why not\" maxlength=\"300\"> <button onclick=\"wfRefuse({id},'{csrf}')\">Refuse</button></p>",
            id = it.id,
            short = esc(short),
            csrf = esc(csrf)
        ));
    } else if it.state == super::store::APPROVED {
        s.push_str(&format!(
            "<p><input id=\"wf-reason\" placeholder=\"why not\" maxlength=\"300\"> <button onclick=\"wfRefuse({id},'{csrf}')\">Withdraw the approval</button></p>",
            id = it.id,
            csrf = esc(csrf)
        ));
    }
    s.push_str("<p id=\"wf-out\" role=\"status\"></p><h3>Diff</h3>");
    s.push_str(&format!("<pre class=\"wf-diff\">{}</pre>", esc(&it.diff)));
    s
}

pub fn list(items: &[Item]) -> String {
    if items.is_empty() {
        return "<p>No workflow changes.</p>".into();
    }
    let mut s = String::from("<table class=\"wf\"><tr><th>#</th><th>Repository</th><th>State</th><th>Red</th><th>Agent</th></tr>");
    for it in items.iter().rev() {
        let red = serde_json::from_str::<Vec<serde_json::Value>>(&it.delta)
            .unwrap_or_default()
            .iter()
            .filter(|f| f["level"] == "red")
            .count();
        s.push_str(&format!(
            "<tr><td><a href=\"workflow-changes?id={id}\">{id}</a></td><td>{repo}</td><td>{state}</td><td>{red}</td><td>{agent}</td></tr>",
            id = it.id,
            repo = esc(&it.repo),
            state = esc(&it.state),
            agent = esc(&it.agent)
        ));
    }
    s + "</table>"
}

pub fn enrol(rp: &str, user: &str, csrf: &str) -> String {
    format!(
        "<p>Creates a credential on your phone or security key and shows the lines to add to the configuration. warte stores nothing here: a credential counts only once the operator adds it.</p><p><button onclick=\"wfEnrol('{rp}','{user}','{csrf}')\">Create a credential</button></p><pre id=\"wf-out\"></pre>",
        rp = esc(rp),
        user = esc(user),
        csrf = esc(csrf)
    )
}

/// The owner's chores for workflow changes: approving a submitted change
/// (P2, it cannot be undone once pushed) and the GitHub review of a pushed
/// one that warte waits for before it merges (P2).
pub fn chores(items: &[Item], now: i64) -> Vec<crate::owneractions::priority::Chore> {
    use crate::owneractions::priority::{Chore, Prio};
    let at = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap_or_default()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let mut out = Vec::new();
    for it in items {
        let short = &it.head_sha[..12.min(it.head_sha.len())];
        let red = serde_json::from_str::<Vec<serde_json::Value>>(&it.delta)
            .unwrap_or_default()
            .iter()
            .filter(|f| f["level"] == "red")
            .count();
        let (title, why, unblocks, url) = match it.state.as_str() {
            super::store::SUBMITTED => (
                format!("approve or refuse workflow change {} for {}", it.id, it.repo),
                format!("commit {short} from {}, {red} red flags warte computed", it.agent),
                "the agent's workflow change can be pushed",
                format!("workflow-changes?id={}", it.id),
            ),
            super::store::PUSHED if it.pr.is_some() => (
                format!("review pull request #{} in {} on GitHub", it.pr.unwrap_or(0), it.repo),
                format!("workflow change {} at {short}; warte merges after your review and green checks", it.id),
                "the approved workflow change merges",
                format!("https://github.com/{}/pull/{}", it.repo, it.pr.unwrap_or(0)),
            ),
            _ => continue,
        };
        let since = if it.state == super::store::SUBMITTED {
            it.created_at
        } else {
            it.pushed_at.unwrap_or(it.created_at)
        };
        out.push(Chore {
            id: None,
            machine: "any".into(),
            title,
            why,
            unblocks: Some(unblocks.into()),
            reversible: false,
            undo_said: Some(false),
            command: None,
            url: Some(url),
            from: "warte".into(),
            posted_by: None,
            prio: Prio {
                rank: 2,
                reason: format!(
                    "P2: a workflow change cannot be undone once pushed, waiting {} min",
                    (now - since).max(0) / 60
                ),
                waiting: 0,
            },
            at: at(since),
            red: vec![],
            stale: false,
            done_when: None,
            computer: false,
            key: Some(format!("wf:{}", it.id)),
            lane: None,
        });
    }
    out
}
