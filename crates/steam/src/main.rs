//! Talks to Steam for the interface, because Steam counts a program that does so as running Wallpaper Engine.
//! It only lives while it is needed: when its input ends, so does it.
#![windows_subsystem = "windows"]
mod wire;

use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;
use steamworks::*;
use wire::*;

const APP: AppId = AppId(431960);

/// Asks may be longer than any search, but not endless.
const LONGEST: usize = 1 << 16;

fn say(t: &Tell) {
    let mut out = std::io::stdout().lock();
    let ok = serde_json::to_writer(&mut out, t).is_ok() && writeln!(out).and_then(|_| out.flush()).is_ok();
    if !ok {
        std::process::exit(0);
    }
}

fn have(ugc: &UGC, id: u64) -> Have {
    let id = PublishedFileId(id);
    let s = ugc.item_state(id);
    if !s.contains(ItemState::SUBSCRIBED) {
        Have::No
    } else if s.intersects(ItemState::DOWNLOADING | ItemState::DOWNLOAD_PENDING) {
        ugc.item_download_info(id).filter(|i| i.1 > 0).map_or(Have::Waiting, |(done, all)| Have::Loading(done, all))
    } else if s.contains(ItemState::INSTALLED) {
        Have::Yes
    } else {
        Have::Waiting
    }
}

fn search(c: &Client, s: Search, tell: &Sender<Tell>) {
    let ugc = c.ugc();
    let page = s.page.max(1);
    let q = match s.author {
        Some(a) => {
            let order = match s.sort {
                Sort::Trend | Sort::Votes | Sort::Subscribed => UserListOrder::VoteScoreDesc,
                Sort::New => UserListOrder::CreationOrderDesc,
                Sort::Updated => UserListOrder::LastUpdatedDesc,
            };
            ugc.query_user(SteamId::from_raw(a).account_id(), UserList::Published, UGCType::ItemsReadyToUse, order, AppIDs::ConsumerAppId(APP), page)
        }
        None => {
            let kind = match s.sort {
                Sort::Trend => UGCQueryType::RankedByTrend,
                Sort::Votes => UGCQueryType::RankedByVote,
                Sort::New => UGCQueryType::RankedByPublicationDate,
                Sort::Updated => UGCQueryType::RankedByLastUpdatedDate,
                Sort::Subscribed => UGCQueryType::RankedByTotalUniqueSubscriptions,
            };
            ugc.query_all(kind, UGCType::ItemsReadyToUse, AppIDs::ConsumerAppId(APP), page)
        }
    };
    let n = s.n;
    let Ok(mut q) = q else {
        let _ = tell.send(Tell::Missed { n, why: "Steam did not take the search".into() });
        return;
    };
    if s.author.is_none() {
        if !s.text.trim().is_empty() {
            q = q.set_search_text(s.text.trim());
        }
        if s.sort == Sort::Trend {
            q = q.set_ranked_by_trend_days(s.days.clamp(1, 365));
        }
    }
    q = s.with.iter().fold(q, |q, t| q.add_required_tag(t));
    q = s.without.iter().fold(q, |q, t| q.add_excluded_tag(t));
    let tell = tell.clone();
    q.set_return_long_description(true).set_allow_cached_response(120).fetch(move |r| {
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                let _ = tell.send(Tell::Missed { n, why: format!("Steam: {e}") });
                return;
            }
        };
        let item = |i: u32| {
            let x = r.get(i)?;
            Some(Item {
                id: x.published_file_id.0,
                title: x.title,
                about: x.description,
                preview: r.preview_url(i).unwrap_or_default(),
                author: x.owner.raw(),
                tags: x.tags,
                size: x.file_size as u64,
                made: x.time_created as i64,
                updated: x.time_updated as i64,
                subscribers: r.statistic(i, UGCStatisticType::Subscriptions).unwrap_or(0),
                score: x.score,
                votes: x.num_upvotes + x.num_downvotes,
                have: Have::No,
            })
        };
        let items = (0..r.returned_results()).filter_map(item).collect();
        let _ = tell.send(Tell::Found { n, total: r.total_results(), items });
    });
}

fn main() {
    let client = match Client::init_app(APP) {
        Ok(c) => c,
        Err(SteamAPIInitError::NoSteamClient(_)) => return say(&Tell::Failed("Steam is not running".into())),
        Err(e) => return say(&Tell::Failed(format!("Steam does not answer: {e}"))),
    };
    let ugc = client.ugc();
    say(&Tell::Ready);

    let (ask, asked) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok).filter(|l| l.len() < LONGEST) {
            if let Ok(a) = serde_json::from_str::<Ask>(&line) {
                if ask.send(a).is_err() {
                    return;
                }
            }
        }
    });
    let (tell, told) = channel::<Tell>();
    // What Steam is still working on: answers, downloads with the last thing said about them, and names.
    let (mut open, mut loading, mut names) = (0u32, Vec::<(u64, Have)>::new(), BTreeSet::<u64>::new());
    loop {
        let busy = open > 0 || !loading.is_empty() || !names.is_empty();
        match asked.recv_timeout(Duration::from_millis(if busy { 30 } else { 400 })) {
            Ok(Ask::Search(s)) => {
                open += 1;
                search(&client, s, &tell);
            }
            Ok(Ask::Subscribe(id)) => {
                open += 1;
                let tell = tell.clone();
                ugc.subscribe_item(PublishedFileId(id), move |r| _ = tell.send(r.map_or_else(|e| Tell::Wrong { id, why: format!("Steam: {e}") }, |_| Tell::Have { id, have: Have::Waiting })));
            }
            Ok(Ask::Unsubscribe(id)) => {
                open += 1;
                let tell = tell.clone();
                ugc.unsubscribe_item(PublishedFileId(id), move |r| _ = tell.send(r.map_or_else(|e| Tell::Wrong { id, why: format!("Steam: {e}") }, |_| Tell::Have { id, have: Have::No })));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) if open > 0 => std::thread::sleep(Duration::from_millis(20)),
            Err(RecvTimeoutError::Disconnected) => return,
        }
        client.run_callbacks();
        while let Ok(mut t) = told.try_recv() {
            open = open.saturating_sub(1);
            match &mut t {
                Tell::Found { items, .. } => {
                    for i in items {
                        i.have = have(&ugc, i.id);
                        if matches!(i.have, Have::Waiting | Have::Loading(..)) && !loading.iter().any(|l| l.0 == i.id) {
                            loading.push((i.id, i.have));
                        }
                        // Strangers' names have to be fetched first.
                        let who = SteamId::from_raw(i.author);
                        if client.friends().request_user_information(who, true) {
                            names.insert(i.author);
                        } else {
                            say(&Tell::Name { id: i.author, name: client.friends().get_friend(who).name() });
                        }
                    }
                }
                Tell::Have { id, have: Have::Waiting } => {
                    ugc.download_item(PublishedFileId(*id), true);
                    loading.retain(|l| l.0 != *id);
                    loading.push((*id, Have::Waiting));
                }
                Tell::Have { id, .. } => loading.retain(|l| l.0 != *id),
                _ => {}
            }
            say(&t);
        }
        loading.retain_mut(|(id, last)| {
            let now = have(&ugc, *id);
            // Right after subscribing Steam may not know about it yet.
            if now != *last && now != Have::No {
                *last = now;
                say(&Tell::Have { id: *id, have: now });
            }
            now != Have::Yes
        });
        names.retain(|id| {
            let name = client.friends().get_friend(SteamId::from_raw(*id)).name();
            let known = !name.is_empty() && name != "[unknown]";
            if known {
                say(&Tell::Name { id: *id, name });
            }
            !known
        });
    }
}
