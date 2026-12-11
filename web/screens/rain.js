import { createStage, backdrop, GLSL_SCREEN } from './kit.js';

// Rain: a night window. Beyond the glass a city sits far out of focus, its windows and street
// lamps soft discs of sodium orange and warm white, a few cars gliding along a distant road.
// On the glass, beads of rain gather and slowly evaporate while bigger drops slide down in
// fits and starts, each leaving a clear trail and a line of tiny beads. Each drop is a lens: it
// shows a small, sharp, upside-down piece of the city. One full-screen shader; the city is
// evaluated at the refracted position with a focus that sharpens it inside the water.

const FRAG = /* glsl */ `
${GLSL_SCREEN}
varying vec2 vUv;

float skyline(float x){
  return -.2 + .36 * hash11(floor(x * 4.5 + 3.) + uSeed) + .12 * hash11(floor(x * 11. + 7.) + uSeed);
}

vec3 palette(float h){
  if (h < .45) return vec3(1., .48, .14);        // sodium lamps
  if (h < .78) return vec3(1., .78, .52);        // warm windows
  if (h < .92) return vec3(.62, .74, 1.);        // cool windows, screens
  if (h < .97) return vec3(1., .16, .08);        // red
  return vec3(.25, 1., .55);                     // a traffic light
}

// One layer of out-of-focus lights. rs shrinks the discs (focus inside drops).
vec3 lights(vec2 s, float cell, float seed, float rs, float gain, float keep){
  vec3 acc = vec3(0.);
  vec2 ip = floor(s / cell);
  for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++){
    vec2 id = ip + vec2(float(i), float(j));
    float h = hash12(id + seed);
    vec2 c = (id + hash22(id * 1.3 + seed)) * cell;
    float sk = skyline(c.x);
    float dens = smoothstep(sk + .03, sk - .1, c.y) * smoothstep(-1.05, -.7, c.y);
    if (h > dens * keep) continue;
    float h2 = hash12(id * 2.1 + seed + 5.);
    float R = cell * (.25 + .5 * h2 * h2) * rs;
    float d = length(s - c);
    float disc = smoothstep(R, R * (.7 - .2 * rs), d) * (.8 + .2 * smoothstep(.3 * R, R, d));
    float tw = .92 + .08 * sin(uTime * (.15 + .25 * h2) + h * 60.);
    float h3 = hash12(id * 3.7 + seed + 2.);
    acc += palette(fract(h * 7.3 + h2)) * disc * tw * (.2 + .8 * h3 * h3 * h3 + .3 * h2);
  }
  return acc * gain;
}

// Cars on a distant road, gliding slowly both ways.
vec3 cars(vec2 s, float rs){
  vec3 acc = vec3(0.);
  float a = uRes.x / uRes.y;
  float W = 2. * a + .6;
  for (int i = 0; i < 6; i++){
    float fi = float(i);
    float dir = mod(fi, 2.) < .5 ? 1. : -1.;
    float v = .022 + .01 * hash11(fi + 3.);
    float x = mod(hash11(fi * 5.1 + uSeed) * W + dir * uTime * v, W) - W * .5;
    vec2 c = vec2(x, -.66 - .02 * dir);
    vec3 tint = dir > 0. ? vec3(1., .82, .6) : vec3(1., .13, .06);
    float R = .045 * rs;
    for (int k = 0; k < 2; k++){
      vec2 cc = c + vec2((float(k) - .5) * .06, 0.);
      float d = length(s - cc);
      acc += tint * smoothstep(R, R * .82, d) * .8;
    }
  }
  return acc;
}

// The city beyond the glass at s; focus 0 = far out of focus, 1 = as seen through a drop.
vec3 city(vec2 s, float focus){
  float rs = mix(1., .5, focus);
  float g = mix(1., 2.2, focus);
  float sk = skyline(s.x);
  vec3 sky = mix(vec3(.0060, .0045, .0042), vec3(.0016, .0020, .0036), smoothstep(-.1, .9, s.y));
  vec3 col = sky;
  col = mix(col, vec3(.0022, .0020, .0024), smoothstep(sk - .02, sk - .12, s.y) * .7);
  col += lights(s, .07, 1. + uSeed, rs, .075 * g, .22) + lights(s + .31, .16, 9. + uSeed, rs, .07 * g, .4);
  // The city's own glow low in the sky.
  col += vec3(.006, .0035, .002) * exp(-max(s.y - sk, 0.) * 3.) * smoothstep(-1.1, -.4, s.y);
  col += cars(s, rs) * .035 * g;
  return col;
}

// Drops that slide down in tall columns, leaving a clear trail and a line of beads.
// out: xy refraction offset (lens), z drop coverage, w trail (glass wiped clear).
vec4 slide(vec2 s, float scale, float seed){
  vec2 p = s * scale;
  float colI = floor(p.x);
  p.y += hash11(colI * 3.7 + seed) * 3.;
  vec2 id = vec2(colI, floor(p.y / 3.));
  vec3 n = vec3(hash12(id + seed), hash12(id * 1.7 + seed + 4.), hash12(id * 2.3 + seed + 9.));
  vec2 st = vec2(fract(p.x), mod(p.y, 3.));
  float P = 11. + 9. * n.x;
  float ph = fract(uTime / P + n.y);
  float prog = ph + .045 * sin(ph * 18.85 + n.z * 6.);    // stop-start
  float dy = 3.2 - prog * 3.4;
  float path = .5 + (n.z - .5) * .45 + .1 * sin(st.y * 2.3 + n.z * 6.) + .05 * sin(st.y * 5.1 + n.x * 9.);
  float pathD = .5 + (n.z - .5) * .45 + .1 * sin(dy * 2.3 + n.z * 6.) + .05 * sin(dy * 5.1 + n.x * 9.);
  float r = .14 + .07 * n.x;
  vec2 q = (st - vec2(pathD, dy)) / vec2(r, r * 1.2);
  q.x *= 1. + .3 * max(q.y, 0.);                            // a little narrower on top
  float d = length(q);
  float m = smoothstep(1., .8, d) * step(.25, n.z);         // some columns are dry
  vec2 off = q * m;
  // The trail above the drop: wiped glass that fogs over again further up.
  float above = st.y - dy;
  float tw = smoothstep(r * .7, r * .2, abs(st.x - path)) * smoothstep(0., .15, above) * exp(-above * .55) * step(.25, n.z);
  // Beads left behind on the trail.
  float bi = floor(st.y * 5.);
  float bh = hash12(vec2(bi, colI) + seed + 17.);
  vec2 bc = vec2(path, (bi + .5) / 5.);
  float br = r * (.2 + .3 * bh);
  vec2 bq = (st - bc) / br;
  float bm = smoothstep(1., .7, length(bq)) * step(.45, bh) * step(0., (bc.y - dy)) * exp(-max(bc.y - dy, 0.) * .3) * step(.25, n.z);
  off += bq * bm;
  return vec4(off, max(m, bm), tw);
}

// Small beads of rain that land, sit, and slowly evaporate.
vec3 beads(vec2 s, float scale, float seed){
  vec2 p = s * scale;
  vec2 id = floor(p);
  vec2 st = fract(p) - .5;
  vec3 n = vec3(hash12(id + seed), hash12(id * 1.9 + seed + 3.), hash12(id * 2.7 + seed + 8.));
  vec2 c = (n.xy - .5) * .5;
  float life = fract(uTime / (30. + 30. * n.x) + n.y);
  float vis = smoothstep(0., .08, life) * (1. - smoothstep(.45, 1., life));
  float r = (.1 + .2 * n.z * n.z) * (.55 + .45 * vis);
  vec2 q = (st - c) / r;
  float m = smoothstep(1., .75, length(q)) * vis * step(.3, n.z);
  return vec3(q * m, m);
}

void main(){
  vec2 s = stagePos();
  vec4 a = slide(s, 3.2, 1. + uSeed);
  vec4 b = slide(s + 7.7, 5.5, 5. + uSeed);
  vec3 c1 = beads(s, 14., 2. + uSeed);
  vec3 c2 = beads(s + 3.3, 24., 6. + uSeed) * step(.5, hash12(floor((s + 3.3) * 24.) + 40.));
  // q: where in its drop this pixel sits (-1..1 from the centre), whichever drop covers it.
  vec2 q = a.xy + b.xy + c1.xy + c2.xy;
  float m = clamp(a.z + b.z + c1.z + c2.z, 0., 1.);
  float wiped = max(a.w, b.w * .8);

  // A drop is a lens: it shows a patch of the city around it, flipped and sharp, the patch
  // growing with the drop. Elsewhere the glass is a little fogged.
  vec2 at = s - (a.xy * .13 + b.xy * .08 + c1.xy * .035 + c2.xy * .016);
  vec3 col = city(at, clamp(a.z + b.z * .7 + c1.z * .25, 0., 1.));
  vec3 fog = vec3(.0058, .0050, .0052) + city(s * .5 + vec2(0., -.25), 0.) * .2;
  float fogAmt = .3 * (1. - max(m, wiped * .85));
  col = mix(col, fog, fogAmt) + fog * .25 * m;
  // Drops darken toward their edges, where the light bends away, except along the bottom rim,
  // which catches the glow of the street below; a faint glint sits near the top.
  float r = length(q);
  col *= 1. - .3 * m * smoothstep(.6, 1., r);
  col += vec3(.012, .008, .006) * m * smoothstep(.6, .95, r) * smoothstep(.1, -.7, q.y);
  col += vec3(.010, .010, .012) * m * exp(-dot(q - vec2(-.3, .45), q - vec2(-.3, .45)) * 30.);
  gl_FragColor = vec4(col, 1.);
}`;

export function create({ seed = 0 } = {}) {
  const stage = createStage(seed);
  backdrop(stage, FRAG);
  return {
    scene: stage.scene,
    camera: stage.camera,
    budget: 1.8e6,
    look: { exposure: 1.3, purkinje: 0.15 },
    setSize: stage.setSize,
    update(t) { stage.common.uTime.value = t; },
    dispose: stage.dispose,
  };
}
