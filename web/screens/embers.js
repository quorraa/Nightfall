import { THREE, createStage, backdrop, seeded, GLSL_SCREEN } from './kit.js';

// Embers: the last of a fire, seen up close and low. A charred log lies across the bottom of the
// frame, out of focus, its upper edge rimmed by the coals glowing behind it and its cracks
// still alive; the glow breathes slowly, a little smoke curls up through it, and sparks drift up
// into the dark, swaying, cooling from orange to red and going out. A few float right by the
// eye, large and soft. The backdrop is one full-screen shader; the sparks are GPU points whose
// whole flight is a function of time.

const FRAG = /* glsl */ `
${GLSL_SCREEN}
uniform float uBreath;
varying vec2 vUv;

vec3 fireCol(float t){
  // Deep red into orange; never toward white.
  // Little green: tone mapping compresses red first, and too much green turns fire tan.
  t = max(t, 0.);
  return vec3(1., .15, .018) * t + vec3(0., .06, .012) * t * t;
}

const vec2 FIRE = vec2(0., -.80);     // the heart of the coals, between the logs

// The glow of the coals at p: a hot heart between the logs, patchy, breathing.
float coalGlow(vec2 p){
  vec2 d = (p - FIRE) * vec2(.55, p.y < FIRE.y ? 4. : 1.6);
  float patchy = .5 + .5 * fbm3(vec2(p.x * 2.2 + uSeed, uTime * .02));
  return exp(-dot(d, d) * 9.) * (.55 + .45 * patchy) * uBreath;
}

// One charred log, out of focus, its burnt end in the coals at tip and its length running off
// the frame along -dir: soft edges, rim-lit along the top by the coals, cracks that still glow,
// the end glowing most. Returns coverage; colour in c.
float logShape(vec2 s, vec2 tip, float ang, float R, float seed, out vec3 c){
  vec2 t = vec2(cos(ang), sin(ang)), n = vec2(-t.y, t.x);
  if (t.x > 0.) n = -n;                               // n points up
  vec2 q = s - tip;
  float u = dot(q, t);                                // 0 at the tip, negative along the log
  R *= 1. + .06 * sin(u * 7. + seed) + .1 * smoothstep(-.1, 0., u) * -1.;   // knots; the end burnt thinner
  float v = dot(q, n) / R;                            // -1 underside .. 1 top
  float side = length(vec2(max(u, 0.) / R, v));       // rounded end
  float cov = smoothstep(1.1, .86, max(abs(v), side));
  if (cov <= 0.) { c = vec3(0.); return 0.; }
  float grain = fbm3(vec2(u * 2.6, v * 2.) + seed);
  float near = coalGlow(s - n * R * (v - .2));         // the coals just under this part of the log
  float end = exp(u * 22.) * smoothstep(-.2, .9, v);  // u <= 0: the burnt end face, fading along the log
  float rim = smoothstep(.4, 1., v) * near;
  float cracks = smoothstep(.6, .78, fbm3(vec2(u * 6., v * 3.) + seed * 3.)) * smoothstep(-.6, .7, v);
  float alive = .55 + .45 * sin(uTime * .19 + u * 4. + seed) * sin(uTime * .11 + u * 9.);
  vec3 charred = vec3(.0032, .0026, .0024) * (.5 + .9 * grain);
  c = charred + fireCol(rim * .9 + cracks * alive * (near * 1.2 + end * .5) + end * .12 * uBreath + cracks * .012);
  return cov;
}

void main(){
  vec2 s = stagePos();
  float T = uTime, B = uBreath;
  float x = s.x, y = s.y;
  vec3 col = vec3(0.);

  // The coals between and behind the logs.
  float g = coalGlow(s);
  col += fireCol(1.25 * g);
  // The air over the fire: a soft warmth that fades upward and outward.
  vec2 f = s - FIRE;
  float up = max(f.y, 0.);
  float spread = exp(-f.x * f.x * (.9 / (1. + up * 1.5)));
  col += vec3(.040, .0060, .0010) * B * spread * exp(-up * 2.2);
  col += vec3(.005, .0008, .0002) * exp(-length(f) * .9);

  // Smoke: faint, slow wisps rising off the fire, lit from below.
  vec2 sp = vec2(x * 1.2, y * .8 - T * .02);
  vec2 w = vec2(fbm3(sp * 1.3 + vec2(0., T * .008)), fbm3(sp * 1.3 + 5.2));
  float smoke = smoothstep(.48, .85, fbm(sp * 1.8 + w * 1.7 + uSeed));
  col += vec3(.018, .0035, .001) * smoke * smoothstep(-.8, -.55, y) * exp(-up * 1.4) * spread * B;

  // Logs burnt down to stubs pointing into the coals from both sides, the nearer ones last.
  vec3 c;
  float k = logShape(s, vec2(.30, -.80), 3.141593 - .10, .085, 4. + uSeed, c);   // behind, from the right
  col = mix(col, c, k);
  k = logShape(s, vec2(.16, -.87), .13, .13, 1. + uSeed, c);                     // from the left
  col = mix(col, c, k);
  k = logShape(s, vec2(-.20, -.95), 3.141593 - .19, .15, 7. + uSeed, c);         // nearest, from the right
  col = mix(col, c, k);
  // A last, closer coal at the very bottom edge, deeply blurred.
  col += fireCol(.25 * B * exp(-pow((y + 1.05) / .05, 2.)) * exp(-x * x * 1.5) * (.5 + .5 * fbm3(vec2(x * .9 + 3., T * .015))));

  gl_FragColor = vec4(col, 1.);
}`;

const SPARK_VERT = /* glsl */ `
attribute vec4 aR;
attribute float aNear;
uniform float uTime, uPx, uWind;
uniform vec2 uRes;
varying vec3 vC;
varying float vSoft;
void main(){
  float a = uRes.x / uRes.y;
  float life = 6. + 10. * aR.x;
  float ph = fract(uTime / life + aR.y);
  float age = ph * life;
  // Born over the coals, most of them near the heart of the fire.
  float u = aR.z * 2. - 1.;
  float x0 = u * abs(u) * .6;
  float y0 = -.80 + .05 * aR.w;
  float k = .3;
  float v0 = .14 + .3 * fract(aR.x * 7.31);
  float y = y0 + v0 * (1. - exp(-age * k)) / k + .004 * age;
  float sway = sin(age * (.5 + .7 * aR.w) + aR.y * 6.283) * .035 * pow(age, .7);
  float x = x0 + sway + uWind * age + (aR.z - .5) * .012 * age;
  float heat = exp(-age / (1.8 + 4. * aR.w));
  float fade = smoothstep(0., .6, age) * (1. - smoothstep(.85, 1., ph));
  float flick = 1. + .18 * sin(uTime * (1.5 + 2.5 * aR.w) + aR.x * 50.);
  vec3 c = mix(vec3(.6, .06, .008), vec3(1., .30, .05), heat);
  float size = 3. + 4. * aR.w * aR.w;
  float I = (.3 + 2.4 * heat) * fade * flick;
  vSoft = 0.;
  if (aNear > .5){
    // Close to the eye: drifts across the whole frame, big, soft and dim.
    y = -1.2 + 2.6 * ph;
    x = (aR.z * 2. - 1.) * a * .9 + sin(uTime * .07 + aR.w * 6.) * .08 + uWind * 3. * age;
    size = 22. + 34. * aR.w;
    I = .045 * (1. - abs(ph * 2. - 1.));
    c = mix(vec3(.9, .2, .04), vec3(1., .4, .1), aR.x);
    vSoft = 1.;
  }
  vC = c * I;
  gl_Position = vec4(x / a, y, 0., 1.);
  gl_PointSize = size * uPx;
}`;

const SPARK_FRAG = /* glsl */ `
varying vec3 vC;
varying float vSoft;
void main(){
  vec2 p = gl_PointCoord * 2. - 1.;
  float r2 = dot(p, p);
  if (r2 > 1.) discard;
  // A tight glowing point, or for the near ones a soft disc with a slightly brighter rim.
  float sharp = exp(-r2 * 7.);
  float r = sqrt(r2);
  float soft = smoothstep(1., .82, r) * (.75 + .25 * smoothstep(.4, .9, r));
  gl_FragColor = vec4(vC * mix(sharp, soft, vSoft), 1.);
}`;

export function create({ seed = 0 } = {}) {
  const stage = createStage(seed);
  const uBreath = { value: 1 };
  backdrop(stage, FRAG, { uBreath });

  const rnd = seeded(seed + 3);
  const N = 420, NEAR = 8;
  const aR = new Float32Array((N + NEAR) * 4), aNear = new Float32Array(N + NEAR);
  for (let i = 0; i < N + NEAR; i++) {
    for (let k = 0; k < 4; k++) aR[i * 4 + k] = rnd();
    aNear[i] = i >= N ? 1 : 0;
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(new Float32Array((N + NEAR) * 3), 3));
  geo.setAttribute('aR', new THREE.BufferAttribute(aR, 4));
  geo.setAttribute('aNear', new THREE.BufferAttribute(aNear, 1));
  const uWind = { value: 0 };
  const sparks = new THREE.Points(geo, new THREE.ShaderMaterial({
    uniforms: { uTime: stage.common.uTime, uPx: stage.common.uPx, uRes: stage.common.uRes, uWind },
    vertexShader: SPARK_VERT, fragmentShader: SPARK_FRAG,
    transparent: true, depthTest: false, depthWrite: false, blending: THREE.AdditiveBlending,
  }));
  sparks.frustumCulled = false;
  stage.scene.add(sparks);

  return {
    scene: stage.scene,
    camera: stage.camera,
    budget: 2.1e6,
    look: { exposure: 1.3, purkinje: 0.0 },
    setSize: stage.setSize,
    update(t) {
      stage.common.uTime.value = t;
      // The fire breathes over half a minute or so; a faint draught leans the sparks.
      uBreath.value = 0.82 + 0.12 * Math.sin(t * 0.21) * Math.sin(t * 0.047 + 0.6) + 0.06 * Math.sin(t * 0.013);
      uWind.value = 0.006 * Math.sin(t * 0.031) + 0.003 * Math.sin(t * 0.0083 + 2);
    },
    dispose: stage.dispose,
  };
}
