// Gives scene scripts their objects. Everything real happens in the native `host` functions.
(() => {
'use strict';
const host = globalThis.__host;
delete globalThis.__host;

// ---- Values ----
const BOOL = 0, NUM = 1, TEXT = 5, ANY = -1;
const VEC = { 2: Vec2, 3: Vec3, 4: Vec4 };
const wrap = v => Array.isArray(v) ? new VEC[v.length](...v) : v;
const numbers = (v, n) => {
	const a = [v.x, v.y, v.z, v.w].slice(0, n);
	return a.every(x => typeof x === 'number') ? a : undefined;
};
// Only values of the right type reach a property; anything else is ignored.
const fit = (v, t) => {
	if (v === undefined || v === null) return undefined;
	switch (t) {
	case BOOL: return typeof v === 'boolean' ? v : undefined;
	case NUM: return typeof v === 'number' ? v : undefined;
	case TEXT: return String(v);
	case ANY: return typeof v === 'object' ? numbers(v, v instanceof Vec2 ? 2 : v instanceof Vec4 ? 4 : 3) : v;
	}
	return typeof v === 'number' ? new Array(t).fill(v) : typeof v === 'object' ? numbers(v, t) : undefined;
};

const TYPES = {};
const type = (t, names) => names.split(' ').forEach(n => { TYPES[n] = t; });
type(BOOL, 'visible solid disablepropagation copybackground perspective opaquebackground limitrows limitwidth limituseellipsis ' +
	'blockalign castshadow ledsource clampuvs nointerpolation bloom clearenabled camerashake cameraparallax camerafade hdr windenabled ' +
	'pathfollow pathalign pathdeform pathdeformalignstart pathdeformalignend msdf outline blur dropshadow startsilent muteineditor ' +
	'castvolumetrics usecookie spatialization rootmotion transparentsorting fogdistance fogheight repeatsequence disableaftercompletion ' +
	'backgroundplay additive blendin blendout');
type(2, 'parallaxDepth size padding spacing dropshadowoffset pivot');
type(3, 'origin angles scale color backgroundcolor outlinecolor dropshadowcolor controlpoint clearcolor ambientcolor skylightcolor ' +
	'fogdistancecolor fogheightcolor bloomtint gravitydirection winddirection colorn axis ' +
	[0, 1, 2, 3, 4, 5, 6, 7].map(i => `controlpoint${i} controlpointangle${i}`).join(' '));
type(TEXT, 'name text font alignment horizontalalign verticalalign anchor depthtest playbackmode light queuemode ' +
	'blending colorwrite depthwrite cullmode');
const typeOf = name => TYPES[name] ?? NUM;
const DEFAULTS = {
	solid: true, visible: true, alpha: 1, brightness: 1, rate: 1, count: 1, speed: 1, lifetime: 1, volume: 1, zoom: 1, fov: 50, nearz: 0.01,
	farz: 10000, maxrows: 1, maxwidth: 500, pointsize: 32, intensity: 1, radius: 500, exponent: 2, innercone: 30, outercone: 45,
	backgroundbrightness: 1, pathdeformprogress: 1, alignment: 'center', horizontalalign: 'center', verticalalign: 'center', anchor: 'none',
	depthtest: 'disabled', depthwrite: 'disabled', colorwrite: 'enabled', cullmode: 'nocull', blending: 'translucent', playbackmode: 'loop',
	font: 'systemfont_arial', light: 'lpoint', queuemode: 'sequential', clearenabled: true, clampuvs: true, perspectiveoverridefov: 50,
	colorn: [1, 1, 1], gravitydirection: [0, -1, 0], winddirection: [1, 0, 0], bloomtint: [1, 1, 1], bloomstrength: 2, bloomthreshold: 0.65,
	cameraparallaxamount: 0.5, cameraparallaxdelay: 0.1, cameraparallaxmouseinfluence: 0.5, camerashakeamplitude: 0.5, camerashakespeed: 3,
	camerashakeroughness: 1, bloomhdrstrength: 2, bloomhdrthreshold: 1, bloomhdrfeather: 0.1, bloomhdrscatter: 1.619, bloomhdriterations: 8,
	blendtime: 0.5,
};
const fallback = (name, t) => DEFAULTS[name] ?? (t === BOOL ? false : t === NUM ? 0 : t === TEXT ? '' : new Array(t).fill(0));

// ---- Scripts being run ----
const list = [];
let now = null;
const FAILED = Symbol();
const describe = e => e instanceof Error ? `${e.name}: ${e.message} ${(e.stack || '').trim().split('\n')[0].trim()}` : String(e);
const run = (s, f, ...args) => {
	const before = now;
	now = s;
	globalThis.thisLayer = s ? s.layer : null;
	globalThis.thisObject = s ? s.thing : null;
	try {
		return f(...args);
	} catch (e) {
		host.log((s ? s.where + ': ' : '') + describe(e));
		return FAILED;
	} finally {
		now = before;
		globalThis.thisLayer = before ? before.layer : null;
		globalThis.thisObject = before ? before.thing : null;
	}
};
const value = s => wrap(host.get(...s.at, s.name, s.type));
const assign = (s, v) => {
	const x = v === FAILED ? undefined : fit(v, s.type);
	if (x !== undefined) host.set(...s.at, s.name, x);
};
const tell = (f, ...args) => { for (const s of [...list]) if (typeof s.module[f] === 'function') assign(s, run(s, s.module[f], ...args)); };

// ---- Objects of a scene. `_` says where the host finds them: kind, layer, effect or list position, pass. ----
const made = new Map();
const once = (key, make) => {
	let v = made.get(key);
	if (v === undefined) made.set(key, v = make());
	return v;
};
class Thing {
	constructor(...at) { Object.defineProperty(this, '_', { value: at }); }
	getAnimation(name) {
		// Without a name a script gets the animation of the property it sits on.
		const found = name === undefined ? (now && now.thing === this ? host.curve(...this._, now.name) : null) : host.curve(...this._, String(name));
		return found == null ? null : once(`curve ${this._} ${found}`, () => new Animation(this, found));
	}
}
const props = (cls, names) => names.split(' ').forEach(n => {
	const t = typeOf(n);
	Object.defineProperty(cls.prototype, n, {
		enumerable: true, configurable: true,
		get() { return wrap(host.get(...this._, n, t) ?? fallback(n, t)); },
		set(v) { const x = fit(v, t); if (x !== undefined) host.set(...this._, n, x); },
	});
});

class Animation {
	constructor(thing, name) { Object.defineProperty(this, '_', { value: [...thing._, name] }); }
	get name() { return host.curveInfo(...this._)[0]; }
	get fps() { return host.curveInfo(...this._)[1]; }
	get frameCount() { return host.curveInfo(...this._)[2]; }
	get duration() { const [, fps, n] = host.curveInfo(...this._); return n / fps; }
	get rate() { return host.curveDo(...this._, 'rate'); }
	set rate(v) { if (typeof v === 'number') host.curveDo(...this._, 'setRate', v); }
	play() { host.curveDo(...this._, 'play'); }
	pause() { host.curveDo(...this._, 'pause'); }
	stop() { host.curveDo(...this._, 'stop'); }
	isPlaying() { return host.curveDo(...this._, 'playing') === 1; }
	getFrame() { return host.curveDo(...this._, 'frame'); }
	setFrame(v) { host.curveDo(...this._, 'setFrame', Number(v) || 0); }
}

// Sprite sheets, videos, sounds and particle systems share one set of controls.
class Player {
	constructor(layer) { Object.defineProperty(this, '_', { value: layer }); }
	get duration() { return host.player(this._, 'duration'); }
	get rate() { return host.player(this._, 'rate'); }
	set rate(v) { if (typeof v === 'number') host.player(this._, 'setRate', v); }
	play() { host.player(this._, 'play'); }
	pause() { host.player(this._, 'pause'); }
	stop() { host.player(this._, 'stop'); }
	isPlaying() { return host.player(this._, 'playing') === 1; }
}
class TextureAnimation extends Player {
	get frameCount() { return host.player(this._, 'frames'); }
	getFrame() { return host.player(this._, 'time') | 0; }
	setFrame(v) { host.player(this._, 'seek', Number(v) || 0); }
	join() { host.player(this._, 'join'); }
}
const endings = [];
const whenEnded = (count, f) => { if (typeof f === 'function') endings.push({ count, seen: count(), f, who: now }); };
class VideoTexture extends Player {
	get loop() { return host.player(this._, 'looping') === 1; }
	set loop(v) { host.player(this._, 'setLoop', v ? 1 : 0); }
	getCurrentTime() { return host.player(this._, 'time'); }
	setCurrentTime(v) { host.player(this._, 'seek', Number(v) || 0); }
	addEndedCallback(f) { whenEnded(() => host.player(this._, 'ends'), f); }
}

class AnimationLayer extends Thing {
	get fps() { return host.bones(this._[1], 'fps', this._[2]); }
	get frameCount() { return host.bones(this._[1], 'frames', this._[2]); }
	get duration() { return this.frameCount / this.fps; }
	get name() { return host.bones(this._[1], 'name', this._[2]); }
	set name(v) { host.bones(this._[1], 'setName', this._[2], String(v)); }
	play() { host.bones(this._[1], 'play', this._[2]); }
	pause() { host.bones(this._[1], 'pause', this._[2]); }
	stop() { host.bones(this._[1], 'stop', this._[2]); }
	isPlaying() { return !!host.bones(this._[1], 'playing', this._[2]); }
	getFrame() { return host.bones(this._[1], 'frame', this._[2]); }
	setFrame(v) { host.bones(this._[1], 'setFrame', this._[2], Number(v) || 0); }
	addEndedCallback(f) { whenEnded(() => host.bones(this._[1], 'ends', this._[2]) ?? 0, f); }
	// Blend graphs only exist in newer 3D models, which have no layers of this kind.
	setBlendParameter() { return false; }
	getBlendParameter() { return 0; }
	resetBlendParameter() { return false; }
	resetBlendParameters() { return false; }
	requestTarget() { return false; }
	getTarget() { return ''; }
	getState() { return ''; }
	getAvailableTargetRequests() { return []; }
}
props(AnimationLayer, 'visible blend rate additive');

class Layer extends Thing {
	getTransformMatrix() { return new Mat4(host.matrix(this._[1])); }
	rotateObjectSpace(a) { if (a) host.rotate(this._[1], a.x, a.y, a.z); }
	getParent() { return layerAt(host.parent(this._[1])); }
	getChildren() { return host.children(this._[1]).map(layerAt); }
	setParent(parent, attachment, adjust) {
		if (typeof attachment === 'boolean' || attachment === undefined) [attachment, adjust] = [null, attachment];
		host.setParent(this._[1], find(parent), attachment === null ? '' : String(attachment), !!adjust);
	}
	getAttachmentIndex(name) { return host.attachment(this._[1], String(name)); }
	getAttachmentMatrix(a) { return new Mat4(host.attachmentMatrix(this._[1], String(a))); }
	getAttachmentOrigin(a) { return this.getAttachmentMatrix(a).translation(); }
	getAttachmentAngles(a) { return this.getAttachmentMatrix(a).extractEuler(); }
	lookAt(center, up, share = 1, flat = false) { if (center) host.lookAt(this._[1], [center.x, center.y, center.z], up ? [up.x, up.y, up.z] : [0, 1, 0], share, flat); }
	lookAtSmooth(center, speed = 1, up) { this.lookAt(center, up, 1 - Math.exp(-speed * engine.frametime)); }
	lookAtYaw(center, up) { this.lookAt(center, up, 1, true); }
	lookAtYawSmooth(center, speed = 1, up) { this.lookAt(center, up, 1 - Math.exp(-speed * engine.frametime), true); }
}
props(Layer, 'visible origin angles scale parallaxDepth name solid disablepropagation sortorder pathfollow pathprogress pathalign');

const effectAt = (o, e) => e < 0 ? null : once(`effect ${o} ${e}`, () => new Effect(2, o, e, 0));
const materialAt = (o, e, p) => once(`material ${o} ${e} ${p}`, () => material(new Thing(3, o, e, p)));
const partAt = (o, part) => once(`part ${o} ${part}`, () => material(new Thing(4, o, part, 0)));
// Materials have whatever properties their shader has.
const material = thing => new Proxy(thing, {
	get(t, k) { return typeof k !== 'string' || k in t ? Reflect.get(t, k) : wrap(host.get(...t._, k, ANY)); },
	set(t, k, v) {
		if (k in t) return true;
		const old = host.get(...t._, k, ANY), kind = Array.isArray(old) ? old.length : typeof old === 'number' ? NUM : ANY;
		const x = fit(v, kind);
		if (x !== undefined) host.set(...t._, k, x);
		return true;
	},
	has(t, k) { return k in t || host.constants(...t._).includes(k); },
	ownKeys(t) { return [...new Set([...host.constants(...t._), ...Reflect.ownKeys(t)])]; },
	getOwnPropertyDescriptor(t, k) { return Reflect.getOwnPropertyDescriptor(t, k) ?? { enumerable: true, configurable: true, writable: true, value: wrap(host.get(...t._, k, ANY)) }; },
});
class Effect extends Thing {
	get name() { return host.effectName(this._[1], this._[2]); }
	getMaterialCount() { return host.passes(this._[1], this._[2]); }
	getMaterial(i) { return typeof i === 'number' && i >= 0 && i < this.getMaterialCount() ? materialAt(this._[1], this._[2], i) : null; }
	setMaterialProperty(name, v) { for (let i = 0; i < this.getMaterialCount(); i++) this.getMaterial(i)[String(name).toLowerCase()] = v; }
	executeMaterialFunction() {}
}
props(Effect, 'visible');

const DRAWN = 'size color alpha brightness perspective copybackground castshadow colorBlendMode ledsource clampuvs nointerpolation ' +
	'pathdeform pathdeformmode pathdeformorientation pathdeformprogress pathdeformwidth pathdeformlength pathdeformfeather';
class EffectLayer extends Layer {
	getEffectCount() { return host.effects(this._[1]); }
	getEffect(e) { return effectAt(this._[1], host.effect(this._[1], typeof e === 'number' ? e : -1, typeof e === 'number' ? '' : String(e))); }
	transformAttachmentToTexture(layer, name) {
		const o = find(layer);
		if (o < 0) return new Mat3();
		const m = host.toTexture(this._[1], o, String(name));
		return new Mat3([m[0], m[1], 0, m[2], m[3], 0, m[4], m[5], 1]);
	}
}
props(EffectLayer, DRAWN);

const config = c => typeof c === 'string' ? _Internal.stringifyConfig({ animation: c, name: c }) : _Internal.stringifyConfig(c);
const Boned = base => class extends base {
	getAnimationLayerCount() { return host.bones(this._[1], 'count') ?? 0; }
	getAnimationLayer(a) {
		const i = host.bones(this._[1], 'find', typeof a === 'number' ? a : -1, typeof a === 'number' ? '' : String(a)) ?? -1;
		return i < 0 ? null : once(`layer ${this._[1]} ${i}`, () => new AnimationLayer(6, this._[1], i, 0));
	}
	createAnimationLayer(a, c) { return this.getAnimationLayer(host.bones(this._[1], 'add', 0, config({ ...(typeof a === 'string' ? { animation: a, name: a } : a), ...c })) ?? NaN); }
	playSingleAnimation(a, c) { return this.getAnimationLayer(host.bones(this._[1], 'once', 0, config({ ...(typeof a === 'string' ? { animation: a, name: a } : a), ...c })) ?? NaN); }
	destroyAnimationLayer(a) {
		const l = a instanceof AnimationLayer ? a : this.getAnimationLayer(a);
		return l ? !!host.bones(this._[1], 'remove', l._[2]) : false;
	}
	getBoneCount() { return host.bones(this._[1], 'bones') ?? 0; }
	getBoneIndex(name) { return host.bones(this._[1], 'bone', 0, String(name)) ?? -1; }
	getBoneParentIndex(b) { return host.bones(this._[1], 'boneParent', bone(this, b)) ?? -1; }
	getBoneTransform(b) { return new Mat4(host.boneMatrix(this._[1], bone(this, b), false)); }
	setBoneTransform(b, m) { host.setBoneMatrix(this._[1], bone(this, b), false, m.m); }
	getLocalBoneTransform(b) { return new Mat4(host.boneMatrix(this._[1], bone(this, b), true)); }
	setLocalBoneTransform(b, m) { host.setBoneMatrix(this._[1], bone(this, b), true, m.m); }
	getLocalBoneAngles(b) { return this.getLocalBoneTransform(b).extractEuler().multiply(Math.PI / 180); }
	setLocalBoneAngles(b, a) {
		const t = this.getLocalBoneTransform(b);
		const s = [0, 4, 8].map(i => Math.hypot(t.m[i], t.m[i + 1], t.m[i + 2]));
		this.setLocalBoneTransform(b, Mat4.compose(t.translation(), new Vec3(a).multiply(180 / Math.PI), new Vec3(...s)));
	}
	getLocalBoneOrigin(b) { return this.getLocalBoneTransform(b).translation(); }
	setLocalBoneOrigin(b, o) { const t = this.getLocalBoneTransform(b); t.translation(o); this.setLocalBoneTransform(b, t); }
	applyBonePhysicsImpulse() {}
	resetBonePhysicsSimulation() {}
	getBlendShapeIndex() { return -1; }
	getBlendShapeWeight() { return 0; }
	setBlendShapeWeight() {}
};
const bone = (layer, b) => typeof b === 'number' ? b : layer.getBoneIndex(b);
class ImageLayer extends Boned(EffectLayer) {
	getTextureAnimation() { return host.player(this._[1], 'sheet') ? once(`sheet ${this._[1]}`, () => new TextureAnimation(this._[1])) : null; }
	getVideoTexture() { return host.player(this._[1], 'video') ? once(`video ${this._[1]}`, () => new VideoTexture(this._[1])) : null; }
}
props(ImageLayer, 'alignment');
class TextLayer extends EffectLayer {}
props(TextLayer, 'text font pointsize padding horizontalalign verticalalign anchor limitrows maxrows limitwidth maxwidth opaquebackground ' +
	'backgroundcolor backgroundbrightness limituseellipsis blockalign spacing depthtest msdf outline blur dropshadow outlinethickness ' +
	'outlinecolor blursize dropshadowsize dropshadowopacity dropshadowcolor dropshadowoffset');
class ModelLayer extends Boned(Layer) {
	get rootMotionDeltaTranslation() { return new Vec3(); }
	get rootMotionDeltaYaw() { return 0; }
}
props(ModelLayer, 'perspective rootmotion castshadow');
class Instance extends Thing {}
props(Instance, 'alpha size count speed lifetime rate colorn brightness ' + [0, 1, 2, 3, 4, 5, 6, 7].map(i => `controlpoint${i} controlpointangle${i}`).join(' '));
Object.defineProperty(Instance.prototype, 'size', { // Everywhere else `size` has two parts.
	enumerable: true, configurable: true,
	get() { return host.get(...this._, 'size', NUM) ?? 1; },
	set(v) { if (typeof v === 'number') host.set(...this._, 'size', v); },
});
class PlayedLayer extends Layer {
	play() { host.player(this._[1], 'play'); }
	pause() { host.player(this._[1], 'pause'); }
	stop() { host.player(this._[1], 'stop'); }
	isPlaying() { return host.player(this._[1], 'playing') === 1; }
}
class ParticleLayer extends PlayedLayer {
	get instance() { return once(`instance ${this._[1]}`, () => new Instance(5, this._[1], 0, 0)); }
	emitParticles(n = 1) { host.player(this._[1], 'emit', Math.max(0, n | 0)); }
}
class SoundLayer extends PlayedLayer {}
props(SoundLayer, 'playbackmode volume mintime maxtime attenuation mindistance startsilent muteineditor spatialization');
class LightLayer extends Layer {}
props(LightLayer, 'light color intensity radius exponent innercone outercone density volumetricsscattering volumetricsexponent distance ' +
	'cascadedistance0 cascadedistance1 cascadedistance2 lightsourcesize controlpoint castshadow castvolumetrics');
class CameraLayer extends Layer {
	getPathCount() { return 0; }
	getPath() { return null; }
	getCurrentPath() { return null; }
	playPath() { return false; }
	queuePath() { return false; }
	skipPath() {}
	restartSequence() {}
	isSequenceFinished() { return true; }
}
props(CameraLayer, 'fov zoom queuemode repeatsequence disableaftercompletion backgroundplay');

const KINDS = { image: ImageLayer, shape: ImageLayer, text: TextLayer, particle: ParticleLayer, sound: SoundLayer, light: LightLayer, model: ModelLayer, camera: CameraLayer };
let layers = new Map();
const layerAt = i => {
	if (i < 0) return null;
	let l = layers.get(i);
	if (!l) layers.set(i, l = new (KINDS[host.kind(i)] ?? Layer)(1, i, 0, 0));
	return l;
};
// Layers may be named by object, name, number in the drawing order, or id.
const find = l => l == null ? -1 : l instanceof Layer ? l._[1] : typeof l === 'number' ? host.layers()[l] ?? -1 : host.byName(String(l));

class Asset { constructor(file) { this.file = file; } }
// Scripts that came from the Workshop name the item their files belong to.
const origin = () => String(now?.module.__workshopId ?? '');
class Scene extends Thing {
	getLayer(l) { return layerAt(find(l)); }
	getLayerByID(id) { return layerAt(host.byId(String(id))); }
	getLayerCount() { return host.layers().length; }
	enumerateLayers() { return host.layers().map(layerAt); }
	getLayerIndex(l) { const i = find(l); return i < 0 ? -1 : host.layers().indexOf(i); }
	createLayer(c, at) {
		if (c instanceof Asset) c = c.file;
		if (c === undefined) c = { image: 'models/util/solidlayer.json', size: '1 1' };
		if (at === 'before' || at === 'after') at = now && now.layer ? this.getLayerIndex(now.layer) + (at === 'after') : undefined;
		return layerAt(host.create(typeof c === 'string' ? c : _Internal.stringifyConfig(c), typeof at === 'number' ? at : -1, origin()));
	}
	duplicateLayer(l) { return layerAt(host.duplicate(find(l))); }
	destroyLayer(l) {
		const i = find(l);
		if (i < 0) return false;
		for (const gone of host.destroy(i)) {
			const layer = layers.get(gone);
			for (const s of list.filter(s => s.at[1] === gone)) {
				if (typeof s.module.destroy === 'function') run(s, s.module.destroy);
				list.splice(list.indexOf(s), 1);
			}
			layers.delete(gone);
			if (layer) layer._[1] = -1;
			for (const [k, t] of made) if ((Array.isArray(t._) ? t._[1] : t._) === gone) { made.delete(k); if (Array.isArray(t._)) t._[1] = -1; }
			hover.delete(gone);
			held.delete(gone);
		}
		return true;
	}
	sortLayer(l, at) { const i = find(l); return i >= 0 && host.move(i, at | 0); }
	getInitialLayerConfig(l) { const i = find(l); return i < 0 ? null : JSON.parse(host.config(i)); }
	getActiveCamera() { return null; }
	setActiveCamera() { return false; }
	getCameraTransforms() {
		const c = host.camera();
		return { eye: wrap(c.slice(0, 3)), center: wrap(c.slice(3, 6)), up: wrap(c.slice(6, 9)), zoom: this.zoom };
	}
	setCameraTransforms(c) {
		const v = [c.eye, c.center, c.up].map(v => v && numbers(v, 3));
		if (v.some(v => !v)) return false;
		host.setCamera(v.flat());
		if (typeof c.zoom === 'number') this.zoom = c.zoom;
		return true;
	}
	getAnimation(name) {
		for (const l of host.layers()) {
			const a = layerAt(l).getAnimation(String(name));
			if (a) return a;
		}
		return null;
	}
	createModelData() { throw new Error('models made by scripts are not supported'); }
	destroyModelData() {}
}
props(Scene, 'bloom bloomstrength bloomthreshold clearenabled clearcolor ambientcolor skylightcolor fogdistance fogdistancecolor fogdistancestart ' +
	'fogdistanceend fogdistancestartdensity fogdistanceenddensity fogheight fogheightcolor fogheightstart fogheightend fogheightstartdensity ' +
	'fogheightenddensity fov nearz farz camerashake camerashakespeed camerashakeamplitude camerashakeroughness cameraparallax ' +
	'cameraparallaxamount cameraparallaxdelay cameraparallaxmouseinfluence bloomhdrstrength bloomhdrthreshold bloomhdrfeather bloomhdrscatter ' +
	'bloomhdriterations bloomtint perspectiveoverridefov transparentsorting gravitydirection gravitystrength windenabled winddirection ' +
	'windstrength zoom hdr camerafade');
const scene = globalThis.thisScene = new Scene(0, -1, 0, 0);
globalThis.thisLayer = null;
globalThis.thisObject = null;

// ---- Engine ----
const timers = new Set();
const timer = (f, ms, every) => {
	if (typeof f !== 'function') return null;
	const t = { f, left: ms / 1000, every, who: now };
	timers.add(t);
	return () => timers.delete(t);
};
const audio = {};
const EASE = { linear: t => t, easeIn: t => t * t, easeOut: t => t * (2 - t), easeInOut: t => t < 0.5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t) };
const tweens = new Set();
const components = v => typeof v === 'number' ? [v] : v instanceof Vec4 ? [v.x, v.y, v.z, v.w] : v instanceof Vec3 ? [v.x, v.y, v.z] : [v.x, v.y];
const rebuild = a => a.length === 1 ? a[0] : wrap(a);
const settle = (t, ok) => {
	tweens.delete(t);
	t.state = ok ? 'done' : 'cancelled';
	if (!ok) { if (t.options.onCancelled) run(t.who, t.options.onCancelled); return; }
	if (t.options.onComplete) run(t.who, t.options.onComplete);
	t.after.forEach(f => run(t.who, f));
};
const engine = globalThis.engine = {
	AUDIO_RESOLUTION_16: 16, AUDIO_RESOLUTION_32: 32, AUDIO_RESOLUTION_64: 64,
	runtime: 0, frametime: 0, userProperties: {},
	get timeOfDay() { return host.daytime(); },
	get canvasSize() { return new Vec2(...host.canvas()); },
	get screenResolution() { return new Vec2(...host.screen()); },
	isRunningInEditor: () => false,
	isPortrait() { const s = host.screen(); return s[1] > s[0]; },
	isLandscape() { const s = host.screen(); return s[0] >= s[1]; },
	isDesktopDevice: () => true,
	isMobileDevice: () => false,
	isWallpaper: () => !host.screensaver(),
	isScreensaver: () => host.screensaver(),
	registerAudioBuffers(n = 16) {
		n = n >= 64 ? 64 : n >= 32 ? 32 : 16;
		host.listen();
		return audio[n] ??= { left: new Float32Array(n), right: new Float32Array(n), average: new Float32Array(n) };
	},
	registerAsset: file => new Asset(host.asset(String(file), origin())),
	setTimeout: (f, ms = 0) => timer(f, Number(ms) || 0, 0),
	setInterval: (f, ms) => typeof ms === 'number' && ms > 0 ? timer(f, ms, ms / 1000) : null,
	animate(target, key, ...rest) {
		const options = rest.pop() ?? {}, to = rest.pop(), from = rest.pop();
		const read = typeof target === 'function' ? target : () => target[key];
		const write = typeof key === 'function' ? key : v => { target[key] = v; };
		for (const t of tweens) if (t.target === target && t.key === key) settle(t, false);
		const ms = (a, b, c) => typeof a === 'number' ? a : typeof b === 'number' ? b * 1000 : typeof c === 'number' ? c : 0;
		const t = {
			target, key, read, write, options, to: components(to), from: from === undefined ? null : components(from), after: [], who: now, state: 'running',
			wait: ms(options.delaymilliseconds, options.delayseconds, options.delay) / 1000,
			length: ms(options.milliseconds, options.seconds, options.duration) / 1000, time: 0,
			ease: EASE[options.easing] ?? EASE.linear,
		};
		if (t.from && t.wait <= 0) write(rebuild(t.from));
		tweens.add(t);
		const handle = () => { const running = t.state === 'running'; if (running) settle(t, false); return running; };
		handle.then = f => { if (typeof f === 'function') t.state === 'done' ? f() : t.after.push(f); return handle; };
		return handle;
	},
	openUserShortcut(name) {
		if (!clicking) throw new Error('openUserShortcut can only be called from a cursor click event');
		if (clicking.opened) throw new Error('only one shortcut can be opened per click');
		clicking.opened = true;
		return host.open(String(name));
	},
	isObjectValid: o => !!o && !(o._ && (Array.isArray(o._) ? o._[1] === -1 && !(o instanceof Scene) : false)),
};
globalThis.input = {
	get cursorWorldPosition() { return wrap(host.cursor().slice(0, 3)); },
	get cursorScreenPosition() { return wrap(host.cursor().slice(3, 5)); },
	get cursorLeftDown() { return host.cursor()[5] === 1; },
};
const line = a => a.map(v => typeof v === 'object' && v !== null && !v.toConfigString ? JSON.stringify(v) : String(v)).join(' ');
globalThis.console = { log: (...a) => host.log(line(a)), error: (...a) => host.log(line(a)), warn: (...a) => host.log(line(a)) };
const place = l => l === 'global' ? 'global' : 'screen';
globalThis.localStorage = {
	LOCATION_GLOBAL: 'global', LOCATION_SCREEN: 'screen',
	set(key, v, l) { if (!host.store('set', place(l), String(key), JSON.stringify(v) ?? 'null')) throw new Error('localStorage is full'); },
	get(key, l) { const v = host.stored(place(l), String(key)); return v == null ? undefined : JSON.parse(v); },
	delete(key, l) { return host.store('delete', place(l), String(key), ''); },
	clear(l) { return host.store('clear', place(l), '', ''); },
};

// Dates print the way scripts written for the original expect: no locale support, with the zone spelled out.
const dates = Date.prototype, [plain, plainTime] = [dates.toString, dates.toTimeString];
const zoned = f => function () { const s = f.call(this).replace(/ \(.*\)$/, ''); return isNaN(this) ? s : `${s} (${host.zone()})`; };
dates.toString = zoned(plain);
dates.toTimeString = zoned(plainTime);
dates.toLocaleString = function () { return this.toString(); };
dates.toLocaleDateString = function () { return this.toDateString(); };
dates.toLocaleTimeString = function () { return this.toTimeString(); };
Number.prototype.toLocaleString = function () { return this.toString(); };

// ---- Mouse ----
const MOUSE = ['cursorEnter', 'cursorLeave', 'cursorMove', 'cursorDown', 'cursorUp', 'cursorClick'];
const hover = new Set(), held = new Set();
let clicking = null, pointer = [NaN, NaN, 0];
const mouse = () => {
	const heard = new Set(list.filter(s => s.mouse).map(s => s.at[1]));
	if (!heard.size) return;
	const [wx, wy, wz, sx, sy, down] = host.cursor();
	const [px, py, was] = pointer;
	const moved = sx !== px || sy !== py, pressed = down && !was, released = !down && was;
	pointer = [sx, sy, down];
	if (!moved && !pressed && !released) return;
	const under = new Map(), hits = host.hits();
	for (let i = 0; i < hits.length; i += 3) if (heard.has(hits[i])) under.set(hits[i], [hits[i + 1], hits[i + 2]]);
	const send = (i, f) => {
		for (const s of list.filter(s => s.at[1] === i && typeof s.module[f] === 'function')) {
			clicking = f === 'cursorDown' || f === 'cursorUp' || f === 'cursorClick' ? {} : null;
			run(s, s.module[f], { button: 0, worldPosition: new Vec3(wx, wy, wz), localPosition: new Vec3(...(under.get(i) ?? host.local(i)), 0) });
			clicking = null;
		}
	};
	for (const i of under.keys()) {
		if (!hover.has(i)) { hover.add(i); send(i, 'cursorEnter'); send(i, 'cursorMove'); } else if (moved) send(i, 'cursorMove');
	}
	if (moved) for (const i of held) if (!under.has(i)) send(i, 'cursorMove');
	if (pressed) for (const i of under.keys()) { held.add(i); send(i, 'cursorDown'); }
	if (released) {
		for (const i of under.keys()) { send(i, 'cursorUp'); if (held.has(i)) send(i, 'cursorClick'); }
		for (const i of held) if (!under.has(i)) send(i, 'cursorUp');
		held.clear();
	}
	for (const i of [...hover]) if (!under.has(i)) { hover.delete(i); send(i, 'cursorLeave'); }
};

// ---- What the host calls ----
const things = { 0: () => scene, 1: o => layerAt(o), 2: (o, e) => effectAt(o, e), 3: materialAt, 4: partAt, 5: o => layerAt(o).instance, 6: (o, e) => layerAt(o).getAnimationLayer(e) };
let count = 0, known = '{}', general = '{}';
return {
	// Adds a script to the property it belongs to.
	add(module, k, o, e, p, name, vars, where) {
		const stored = k === 3 || k === 4 ? host.get(k, o, e, p, name, ANY) : undefined;
		const s = {
			id: ++count, module, name, where, at: [k, o, e, p], thing: things[k](o, e, p), layer: o < 0 ? null : layerAt(o), fresh: true,
			type: k === 2 ? BOOL : k === 5 && name === 'size' ? NUM : k !== 3 && k !== 4 ? typeOf(name) :
				Array.isArray(stored) ? stored.length : typeof stored === 'boolean' ? BOOL : typeof stored === 'string' ? TEXT : NUM,
			mouse: MOUSE.some(f => typeof module[f] === 'function'),
			update: typeof module.update === 'function' ? module.update : null,
		};
		if (module.scriptProperties) _Internal.updateScriptProperties(module, vars);
		list.push(s);
		return s.id;
	},
	// Starts every script added since the last call.
	begin(user, settings, media) {
		known = user; general = settings;
		engine.userProperties = _Internal.convertUserProperties(known);
		const fresh = list.filter(s => s.fresh);
		fresh.forEach(s => { s.fresh = false; });
		const each = (f, make) => { for (const s of fresh) if (typeof s.module[f] === 'function') { const v = run(s, s.module[f], make(s)); if (f === 'init') assign(s, v); } };
		each('init', value);
		each('applyUserProperties', () => _Internal.convertUserProperties(known));
		each('applyGeneralSettings', () => JSON.parse(general));
		each('mediaStatusChanged', () => ({ enabled: media }));
	},
	vars(id, vars) { const s = list.find(s => s.id === id); if (s && s.module.scriptProperties) _Internal.updateScriptProperties(s.module, vars); },
	user(changed, all) {
		engine.userProperties = _Internal.convertUserProperties(all);
		for (const s of [...list]) if (typeof s.module.applyUserProperties === 'function') run(s, s.module.applyUserProperties, _Internal.convertUserProperties(changed));
	},
	settings(changed) { for (const s of [...list]) if (typeof s.module.applyGeneralSettings === 'function') run(s, s.module.applyGeneralSettings, JSON.parse(changed)); },
	resized(w, h) { for (const s of [...list]) if (typeof s.module.resizeScreen === 'function') run(s, s.module.resizeScreen, new Vec2(w, h)); },
	media(f, json) {
		for (const s of [...list]) if (typeof s.module[f] === 'function') run(s, s.module[f], JSON.parse(json, (k, v) => Array.isArray(v) && v.length === 3 ? new Vec3(...v) : v));
	},
	frame(dt, runtime, levels) {
		engine.frametime = dt;
		engine.runtime = runtime;
		if (levels) for (const n of [16, 32, 64]) {
			const a = audio[n], at = (n - 16) * 2;
			if (!a) continue;
			a.left.set(levels.subarray(at, at + n));
			a.right.set(levels.subarray(at + n, at + 2 * n));
			for (let i = 0; i < n; i++) a.average[i] = (a.left[i] + a.right[i]) / 2;
		}
		for (const t of [...timers]) {
			t.left -= dt;
			if (t.left > 0) continue;
			if (t.every) t.left = Math.max(t.left + t.every, 0); else timers.delete(t);
			run(t.who, t.f);
		}
		mouse();
		for (const s of [...list]) {
			if (!s.update || s.fresh || s.at[1] === -1 && s.at[0] !== 0) continue;
			const v = run(s, s.update, value(s));
			// A script that fails is not asked again.
			if (v === FAILED) s.update = null; else assign(s, v);
		}
		for (const t of [...tweens]) {
			if (t.wait > 0) { t.wait -= dt; if (t.wait > 0) continue; if (t.from) t.write(rebuild(t.from)); }
			t.from ??= components(t.read());
			t.time += dt;
			const k = t.length > 0 ? Math.min(t.time / t.length, 1) : 1, e = t.ease(k);
			t.write(rebuild(t.to.map((to, i) => k === 1 ? to : t.from[i] + (to - t.from[i]) * e)));
			if (k === 1) settle(t, true);
		}
		for (const e of endings) { const n = e.count(); if (n !== e.seen) { e.seen = n; run(e.who, e.f); } }
	},
	// Whether anything here could change the picture by itself.
	busy() { return timers.size > 0 || tweens.size > 0 || list.some(s => s.update || s.fresh); },
	end() { tell('destroy'); },
};
})()
