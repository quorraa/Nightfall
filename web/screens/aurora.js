import { createStage, backdrop, GLSL_SCREEN } from './kit.js';

// Aurora: green curtains with violet tops ripple slowly over a range of snowy peaks and a frozen
// lake that holds their reflection; a snowbank with a stand of pines sits in front, the stars
// wheel very slowly. One full-screen shader: the curtains are integrated through a few dozen
// height layers (each layer samples the sheets' footprint on the ground, so they read as
// vertical curtains), the land is painted silhouette layers shaded by a low moon from the left.

const FRAG = /* glsl */ `
${GLSL_SCREEN}
uniform float uAur;
varying vec2 vUv;

const float HZ = -.27;        // horizon, stage y
const float TANF = .5;        // tan(half the vertical field of view)

float ridged(vec2 p, int oct){
  float a = .5, s = 0.;
  for (int i = 0; i < 5; i++){ if (i >= oct) break; float n = 1. - abs(vnoise(p) * 2. - 1.); s += a * n * n; p = p * 2.07 + 7.3; a *= .5; }
  return s;
}

// ---------- Land ----------
float farH(float x, int oct){
  float r = ridged(vec2(x * 1.5 + 4.1 + uSeed, 1.7), oct);
  float massif = .6 + .4 * smoothstep(.15, .8, vnoise(vec2(x * .45 + uSeed, 8.)));
  return (.02 + .27 * pow(clamp(r * 1.8, 0., 1.35), 1.6)) * massif;
}
float farY(float x){ return HZ + .012 + farH(x, 5); }
// The far shore: a dark band of forest under the peaks, its crest a fringe of conifer tips.
float shoreY(float x){
  float c = x * 95.;
  float tip = 1. - abs(fract(c) * 2. - 1.);
  return HZ + .006 + .012 * fbm3(vec2(x * 3. + uSeed, 2.)) + .007 * tip * hash11(floor(c) + 3.);
}
// The near edge of the ice, and the snowbank in front of it.
float bankY(float x){ return -.66 + .07 * fbm3(vec2(x * .6 + 2.2 + uSeed, .5)) + .12 * smoothstep(-.3, 1.7, x); }

float pine(vec2 p, float hgt, float wid, float px, out float snow){
  float v = p.y / hgt;
  snow = 0.;
  if (v < -.02 || v > 1.02) return 0.;
  float tiers = 7. + floor(hgt * 12.);
  float tv = fract(v * tiers);
  float hw = wid * pow(1. - clamp(v, 0., 1.), 1.05) * (.5 + .5 * (1. - tv));
  hw = max(hw, v < .08 ? wid * .07 : 0.);
  float cov = smoothstep(hw + px, hw - px, abs(p.x));
  snow = cov * smoothstep(.7, .98, 1. - tv) * smoothstep(.2, .9, -p.x / max(hw, 1e-3));
  return cov;
}
float trees(vec2 s, float px, out float snow){
  float cell = .07;
  float ci = floor(s.x / cell);
  float cov = 0.;
  snow = 0.;
  float a = uRes.x / uRes.y;
  for (int k = -3; k <= 3; k++){
    float id = ci + float(k);
    float h = hash11(id * 1.37 + 11. + uSeed);
    float u = (id + .5) * cell / a;               // -1 .. 1 across the screen
    float dens = smoothstep(.3, .85, u) * .95 + .5 * smoothstep(-.82, -.97, u);
    if (h > dens) continue;
    float xc = (id + .5 + (hash11(id + 5.3) - .5) * .8) * cell;
    float hgt = .2 + .32 * hash11(id + 2.9) + .22 * smoothstep(.5, 1., abs(u));
    float base = bankY(xc) - .02;
    float sn;
    float c = pine(vec2(s.x - xc, s.y - base), hgt, hgt * .21, px, sn);
    snow = mix(snow, sn, c);
    cov = max(cov, c);
  }
  return cov;
}

// ---------- Sky ----------
float stars(vec2 p, float cell, float prob, float px){
  vec2 id = floor(p / cell);
  vec2 h = hash22(id + uSeed);
  if (hash12(id * 1.7 + 3.1) > prob) return 0.;
  vec2 c = (id + .2 + .6 * h) * cell;
  float mag = pow(hash12(id + 9.7), 9.);
  float sig = px * (.75 + 1.2 * mag);
  float tw = 1. + .14 * sin(uTime * (.4 + h.x * .8) + h.y * 40.);
  vec2 d = p - c;
  return (.006 + .05 * h.x * h.y + 2. * mag) * tw * exp(-dot(d, d) / (2. * sig * sig));
}

// The curtains' footprint on the ground: meandering sheets, rayed along their length.
float sheets(vec2 xz){
  float x = xz.x, z = -xz.y, T = uTime;
  float s = 0.;
  for (int k = 0; k < 2; k++){
    float fk = float(k);
    float ph = fk * 2.7 + uSeed;
    float wob = 1.6 * sin(x * .19 + T * .016 + ph) + 1.1 * sin(x * .077 - T * .010 + ph * 1.3)
              + 1.5 * (vnoise(vec2(x * .33 + ph, T * .011)) - .5);
    // A near curtain and a far one whose rippling lower border hangs just over the peaks.
    float d = z - (6. + 12. * fk) - wob * (1. + .7 * fk);
    float band = exp(-d * d * (3. - 1.2 * fk));
    float rays = .25 + 1.1 * pow(vnoise(vec2(x * 2.1 + T * .03 + ph * 5., ph)), 2.2);
    float patchy = smoothstep(.15, .7, vnoise(vec2(x * .085 + T * .0035 + ph, ph * 3.)));
    s += band * rays * patchy * (1. - .3 * fk);
  }
  return s;
}

// March the stretch of the ray that lies inside the curtains' height band (1 .. 3.8 units).
vec3 aurora(vec3 rd, float jit, int N){
  float t0 = max(1. / rd.y, 3.), t1 = min(3.8 / rd.y, 46.);
  if (t1 <= t0) return vec3(0.);
  float dt = (t1 - t0) / float(N);
  vec3 acc = vec3(0.);
  for (int i = 0; i < 40; i++){
    if (i >= N) break;
    float t = t0 + (float(i) + jit) * dt;
    float hf = (rd.y * t - 1.) / 2.8;           // 0 at the curtain's lower edge, 1 at its top
    float d = sheets(rd.xz * t);
    float prof = smoothstep(0., .03, hf) * exp(-hf * 2.4);
    vec3 c = mix(vec3(.10, 1., .42), vec3(.45, .17, .95), smoothstep(.2, .85, hf));
    acc += c * (d * prof * exp(-t * .03));
  }
  return acc * dt;
}

vec3 rayAt(vec2 s){
  vec3 d = normalize(vec3(s.x * TANF, s.y * TANF, -1.));
  float sp = -HZ * TANF, cp = inversesqrt(1. + sp * sp);
  sp *= cp;
  return vec3(d.x, d.y * cp - d.z * sp, d.y * sp + d.z * cp);
}

vec3 hazeCol(){ return vec3(.006, .010, .018) + vec3(.002, .006, .004) * uAur; }
vec3 fillCol(){ return vec3(.0015, .006, .003) * uAur; }     // green sky light on the snow

// Sky, curtains, peaks and the far shore at stage position s (also used, mirrored, by the ice).
vec3 distant(vec2 s, float px, int steps, bool withStars){
  float x = s.x, y = s.y;
  float yF = farY(x), yS = shoreY(x);
  float cF = smoothstep(yF + px, yF - px, y);
  float cS = smoothstep(yS + px, yS - px, y);
  vec3 haze = hazeCol();
  vec3 col = vec3(0.);
  float sky = (1. - cF) * (1. - cS);
  if (sky > 0.){
    vec3 rd = rayAt(s);
    float el = max(rd.y, 0.);
    vec3 c = mix(haze, vec3(.0014, .0020, .0052), smoothstep(0., .45, el));
    c += vec3(.002, .009, .0045) * uAur * exp(-el * 6.) * (.6 + .4 * vnoise(vec2(s.x * 1.5 + uTime * .004, 2.)));
    if (withStars){
      // Stars, turning slowly about a pole above the top left.
      vec2 pole = vec2(-1.1, 1.9);
      float a = uTime * 1.1e-4;
      vec2 q = mat2(cos(a), -sin(a), sin(a), cos(a)) * (s - pole) + pole;
      vec2 p = q * 540.;
      float pp = 540. * px;
      float st = stars(p, 8., .3, pp) * .45 + stars(p + 333., 26., .6, pp) * 1.4;
      vec3 sc = mix(vec3(.75, .85, 1.), vec3(1., .9, .75), hash12(floor(p / 26.)));
      c += sc * st * .045 * smoothstep(0., .2, el);
    }
    if (rd.y > .004) c += aurora(rd, ign(gl_FragCoord.xy), steps) * uAur * .4;
    col = c * sky;
  }
  if (cF > 0.){
    // Peaks: snow lit on the faces turned left toward the low moon, couloirs below the crests.
    float e = .012;
    float m = (farH(x + e, 2) - farH(x - e, 2)) / (2. * e);
    float depth = yF - y;
    float streak = ridged(vec2(x * 20. + depth * m * 7., depth * 5.5), 3);
    float lit = smoothstep(-.5, .8, m + (streak - .45) * .9);
    vec3 snow = mix(vec3(.008, .011, .021), vec3(.050, .060, .092), lit) * (.7 + .4 * streak);
    snow += fillCol() * 2.;
    snow *= mix(.4, 1., smoothstep(0., .12, y - HZ));
    snow = mix(snow, haze, .3 + .3 * exp(-(y - HZ) * 14.));
    col = mix(col, snow, cF * (1. - cS));
  }
  // Mist lying along the far shore.
  float mist = exp(-pow((y - HZ - .02) / .035, 2.)) * (.5 + .5 * fbm3(vec2(x * 1.6 + uTime * .006, 3.)));
  col += haze * 1.4 * mist * (1. - cS);
  if (cS > 0.){
    vec3 forest = vec3(.0030, .0042, .0066) + fillCol() * .4;
    col = mix(col, mix(forest, haze, .25), cS);
  }
  return col;
}

void main(){
  vec2 s = stagePos();
  float px = 2. / uRes.y;
  float x = s.x, y = s.y;

  float sn;
  float cT = trees(s, px, sn);
  float yB = bankY(x);
  float cB = smoothstep(yB + px, yB - px, y);
  float lakeTop = HZ + .003;
  float open = (1. - cT) * (1. - cB);

  vec3 col = vec3(0.);
  if (open > 0.){
    if (y > lakeTop - px) col = distant(s, px, 30, true);
    if (y < lakeTop + px){
      // The ice: the far scene mirrored about the horizon, softened and streaked by the surface,
      // under a dusting of snow that thickens toward the near bank.
      float k = smoothstep(lakeTop + px, lakeTop - px, y);
      float depth = lakeTop - y;
      float streak = vnoise(vec2(x * 1.4, depth * 40. + 3.)) - .5;
      vec2 m = vec2(x + streak * .01, 2. * HZ - y + streak * .006 * (1. + depth * 8.));
      vec3 refl = distant(m, px, 14, false);
      float dust = smoothstep(.25, .75, fbm3(vec2(x * 3.5, depth * 18.) + 9.)) * smoothstep(0., .3, depth);
      vec3 snow = vec3(.012, .015, .025) + fillCol() * 1.2;
      vec3 ice = refl * (.42 - .22 * smoothstep(0., .35, depth)) + vec3(.002, .003, .006);
      col = mix(col, mix(ice, snow, dust * .8), k);
    }
    col *= open;
  }
  if (cB > 0.){
    // The snowbank underfoot: soft wind drifts in perspective (features shrink toward the ice),
    // their left flanks catching the moon.
    float dep = 1. / (yB - y + .07);
    vec2 p = vec2(x * dep * .45 + uSeed, dep * .55);
    float hgt = fbm3(p);
    float hx = fbm3(p + vec2(.04, 0.)) - hgt;
    float lit = clamp(.55 - hx * 16., 0., 1.);
    float rise = smoothstep(-.3, 1.4, x);
    vec3 snow = mix(vec3(.010, .013, .023), vec3(.034, .040, .060), lit) * (.75 + .4 * rise);
    snow *= .6 + .4 * smoothstep(-1., yB, y);
    snow += fillCol() * 1.4;
    col += snow * cB * (1. - cT);
  }
  if (cT > 0.){
    vec3 pine = vec3(.0020, .0027, .0038) + vec3(.022, .027, .042) * sn + fillCol() * .3;
    col += pine * cT;
  }
  gl_FragColor = vec4(col, 1.);
}`;

export function create({ seed = 0 } = {}) {
  const stage = createStage(seed);
  const uAur = { value: 1 };
  backdrop(stage, FRAG, { uAur });
  return {
    scene: stage.scene,
    camera: stage.camera,
    budget: 1.5e6,
    look: { exposure: 1.35, purkinje: 0.25 },
    setSize: stage.setSize,
    update(t) {
      stage.common.uTime.value = t;
      // The display swells and fades over minutes, never quite going out.
      uAur.value = 0.78 + 0.22 * Math.sin(t * 0.011) * Math.sin(t * 0.0047 + 1.3);
    },
    dispose: stage.dispose,
  };
}
