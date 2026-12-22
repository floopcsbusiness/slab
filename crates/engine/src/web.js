// Runs in every page of a web wallpaper before its own scripts: the interface such wallpapers expect, a frame rate limit, and pausing.
(() => {
	const top = window === window.top, post = m => { try { chrome.webview.postMessage(m); } catch {} };
	const raf = window.requestAnimationFrame.bind(window), later = window.setTimeout.bind(window);
	let step = 1000 / 30, next = 0, queue = new Map(), running = new Map(), last = 0, waiting = false, held = false;
	const ask = () => {
		if (waiting || held) return;
		waiting = true;
		const wait = next - performance.now();
		wait > 6 ? later(() => raf(run), wait - 4) : raf(run);
	};
	const run = now => {
		waiting = false;
		if (held) return;
		next = now - next > step ? now + step : next + step;
		[running, queue] = [queue, new Map()];
		for (const f of running.values()) try { f(now); } catch (e) { reportError(e); }
		running.clear();
		if (queue.size) ask();
	};
	window.requestAnimationFrame = f => { queue.set(++last, f); ask(); return last; };
	window.cancelAnimationFrame = i => { queue.delete(i); running.delete(i); };

	const contexts = new Set(), quiet = new Set(), frozen = new Set();
	for (const name of ['AudioContext', 'webkitAudioContext']) {
		const Old = window[name];
		if (Old) window[name] = class extends Old { constructor(...a) { super(...a); contexts.add(this); } };
	}
	const pause = on => {
		if (held === on) return;
		held = on;
		if (on) {
			for (const m of document.querySelectorAll('video, audio')) if (!m.paused) { quiet.add(m); m.pause(); }
			for (const a of document.getAnimations()) if (a.playState === 'running') { frozen.add(a); a.pause(); }
			for (const c of contexts) if (c.state === 'running') { quiet.add(c); c.suspend(); }
		} else {
			for (const m of quiet) m.resume ? m.resume() : m.play().catch(() => {});
			for (const a of frozen) try { a.play(); } catch {}
			quiet.clear(); frozen.clear();
			if (queue.size) ask();
		}
	};
	const settle = m => {
		if ('fps' in m) step = 1000 / m.fps;
		if ('pause' in m) pause(m.pause);
	};
	if (!top) {
		// Frames inside the page follow along.
		window.addEventListener('message', e => { if (e.data && e.data.slabHeld !== undefined && e.source === window.parent) pause(e.data.slabHeld); });
		return;
	}

	let listener, ready = false, user = {}, general = {}, folders = {};
	const tell = (name, ...a) => {
		const f = listener && listener[name];
		if (typeof f === 'function') try { f.apply(listener, a); } catch (e) { reportError(e); }
	};
	const greet = () => {
		if (!ready || !listener) return;
		tell('applyGeneralProperties', general);
		tell('applyUserProperties', user);
		for (const k in folders) tell('userDirectoryFilesAddedOrChanged', k, folders[k]);
	};
	Object.defineProperty(window, 'wallpaperPropertyListener', { configurable: true, get: () => listener, set: v => { listener = v; if (ready) later(greet, 0); } });
	const start = () => { if (!ready) { ready = true; post({ ready: true }); } };
	window.addEventListener('load', () => later(start, 0));
	document.addEventListener('DOMContentLoaded', () => later(start, 5000));

	let hear, asked = {}, media = {}, known = {};
	window.wallpaperRegisterAudioListener = f => { hear = f; post({ hears: !!f }); };
	window.wallpaperRequestRandomFileForProperty = (name, f) => { (asked[name] ??= []).push(f); post({ pick: String(name) }); };
	window.wallpaperMediaIntegration = { PLAYBACK_STOPPED: 0, PLAYBACK_PLAYING: 1, PLAYBACK_PAUSED: 2, playback: { STOPPED: 0, PLAYING: 1, PAUSED: 2 } };
	for (const k of ['Status', 'Properties', 'Thumbnail', 'Playback', 'Timeline'])
		window[`wallpaperRegisterMedia${k}Listener`] = f => {
			media[k] = f;
			if (f && known[k]) later(() => f(known[k]), 0);
			post({ media: true });
		};
	chrome.webview.addEventListener('message', ({ data: m }) => {
		settle(m);
		if (m.pause !== undefined) {
			for (let i = 0; i < window.length; i++) window[i].postMessage({ slabHeld: m.pause }, '*');
			tell('setPaused', m.pause);
		}
		if (m.audio && hear && !held) hear(m.audio);
		if (m.user) { Object.assign(user, m.user); if (ready) tell('applyUserProperties', m.user); }
		if (m.general) { Object.assign(general, m.general); if (ready) tell('applyGeneralProperties', m.general); }
		if (m.folders) { Object.assign(folders, m.folders); if (ready) for (const k in m.folders) tell('userDirectoryFilesAddedOrChanged', k, m.folders[k]); }
		if (m.hello) greet();
		if (m.picked) { const f = (asked[m.picked[0]] || []).shift(); if (f) f(m.picked[0], m.picked[1]); }
		if (m.media) { known[m.media[0]] = m.media[1]; const f = media[m.media[0]]; if (f) f(m.media[1]); }
		if (m.filter !== undefined) document.documentElement.style.filter = m.filter;
	});
})();
