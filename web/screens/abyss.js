import { THREE, createStage, backdrop, seeded, GLSL_SCREEN } from './kit.js';

// Deep sea: far below the surface, faint shafts of light lean down through blue-black water.
// Marine snow sinks past; specks of plankton glow and fade in slow breaths; a few jellyfish
// drift upward, their bells pulsing, their tentacles trailing. Everything is light on black
// (additive), so it stays dark and soft. Backdrop shader + two GPU point clouds + one quad per
// jellyfish whose bell and tentacles are drawn procedurally.

const BACK = /* glsl */ `
${GLSL_SCREEN}
varying vec2 vUv;
void main(){
  vec2 s = stagePos();
  float T = uTime;
  float up = s.y * .5 + .5;                              // 0 bottom .. 1 top
  vec3 col = mix(vec3(.0004, .0012, .0026), vec3(.0040, .0120, .0210), up * up);
  // Light shafts fanning down from a bright patch of surface above the top left.
  vec2 src = vec2(-.5 + .15 * sin(T * .011), 3.2);
  vec2 d = s - src;
  float ang = atan(d.x, -d.y);
  float sway = .02 * sin(T * .05) + .01 * sin(T * .031 + 1.);
  float rays = fbm3(vec2((ang + sway) * 26. + uSeed, T * .02));
  rays = smoothstep(.35, .85, rays) * smoothstep(-1.1, .9, s.y);
  col += vec3(.006, .016, .022) * rays * exp(-length(d) * .25) * 1.6;
  // Drifting murk: barely-there clouds of silt.
  float murk = fbm3(s * 1.2 + vec2(T * .004, T * .002) + uSeed);
  col *= .8 + .45 * murk;
  gl_FragColor = vec4(col, 1.);
}`;

// Marine snow and plankton share one vertex shader; aKind picks the behaviour.
const DOT_VERT = /* glsl */ `
attribute vec4 aR;
attribute float aKind;           // 0 marine snow, 1 glowing plankton
uniform float uTime, uPx;
uniform vec2 uRes;
varying vec3 vC;
varying float vSoft;
void main(){
  float a = uRes.x / uRes.y;
  float W = a + .2;
  float depth = aR.w;            // 0 near .. 1 far
  vec3 c; float size, I;
  float x, y;
  if (aKind < .5){
    // Sinking slowly, drifting with the current, wobbling a little.
    float fall = (.006 + .02 * (1. - depth)) * uTime;
    y = 1.1 - mod(aR.y * 2.2 + fall, 2.2);
    x = -W + mod(aR.x * 2. * W + uTime * (.004 + .006 * (1. - depth)) + .02 * sin(uTime * .3 + aR.z * 20.), 2. * W);
    size = mix(4.5, 1.4, depth) + 1.5 * aR.z;
    I = mix(.05, .012, depth);
    c = vec3(.55, .68, .8);
    vSoft = step(depth, .08);
    if (vSoft > .5){ size = 14. + 12. * aR.z; I = .012; }
  } else {
    // Plankton: drifting in loose swirls, each glowing up and fading on its own slow breath.
    float t = uTime * (.6 + .4 * aR.z);
    x = -W + mod(aR.x * 2. * W + uTime * .008 + .05 * sin(t * .11 + aR.y * 6.), 2. * W);
    y = -1.1 + mod(aR.y * 2.2 + .03 * sin(t * .09 + aR.x * 9.) + uTime * .002, 2.2);
    float b = .5 + .5 * sin(uTime * (.25 + .45 * aR.z) + aR.w * 40.);
    b = b * b * b;
    size = mix(9., 3.5, depth);
    I = (.02 + .6 * b) * mix(1., .35, depth);
    c = mix(vec3(.10, .85, .75), vec3(.25, .45, 1.), aR.z);
    vSoft = 0.;
  }
  vC = c * I;
  gl_Position = vec4(x / a, y, 0., 1.);
  gl_PointSize = size * uPx;
}`;

const DOT_FRAG = /* glsl */ `
varying vec3 vC;
varying float vSoft;
void main(){
  vec2 p = gl_PointCoord * 2. - 1.;
  float r2 = dot(p, p);
  if (r2 > 1.) discard;
  float f = mix(exp(-r2 * 5.), smoothstep(1., .6, sqrt(r2)), vSoft);
  gl_FragColor = vec4(vC * f, 1.);
}`;

// A jellyfish on a quad: x -1..1 across, y -1..1 top to tail, in a frame 1 wide by 2.6 tall.
const JELLY_VERT = /* glsl */ `
varying vec2 vQ;
void main(){ vQ = position.xy * 2.; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.); }`;

const JELLY_FRAG = /* glsl */ `
uniform float uTime, uPulse, uGain, uSeed, uLinePx;
uniform vec3 uCol, uCol2;
varying vec2 vQ;
float hash11(float p){ p = fract(p * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
void main(){
  // Local frame in bell radii, +y up: the bell's centre at (0, 0), the quad spans x -1.05..1.05
  // and y 1.2 (above the bell) .. -4.26 (the tentacle tips).
  vec2 p = vec2(vQ.x * 1.05, (vQ.y - 1.) * 2.73 + 1.2);
  float c = uPulse;                                     // 0 relaxed .. 1 contracted
  float rx = .92 - .14 * c, ry = .72 + .1 * c;
  float px = uLinePx;
  vec3 col = vec3(0.);

  // Bell: a dome over y in [-.15, 1]; brightest at its rim (seen edge-on), faint inside.
  float yb = -.12 - .06 * c;                            // the bell's margin
  if (p.y > yb - .1){
    vec2 e = vec2(p.x / rx, max(p.y, 0.) / ry);
    float d = length(e);
    float inside = 1. - smoothstep(1. - 1.5 * px, 1. + 1.5 * px, d);
    inside *= smoothstep(yb - px, yb + px, p.y);
    float rim = pow(smoothstep(.55, .99, d), 2.) * inside;
    float body = .05 * inside * (1. - .5 * p.y / ry);
    // Radial canals from the apex.
    float ang = atan(p.x, p.y + .05);
    float canals = pow(abs(cos(ang * 4.)), 60.) * inside * .12 * smoothstep(.2, .8, d);
    // Four soft gonads glowing inside, violet.
    float g = 0.;
    for (int i = 0; i < 4; i++){
      float aa = (float(i) - 1.5) * .42;
      vec2 gc = vec2(sin(aa) * .5 * rx, .28 + .12 * cos(aa * 2.));
      vec2 gd = (p - gc) / vec2(.11, .085);
      g += exp(-dot(gd, gd)) * .6;
    }
    // The frilled margin, a bright line along the bottom of the bell.
    float margin = exp(-pow((p.y - yb) / (2. * px + .02), 2.)) * step(abs(p.x), rx * 1.02) * (.6 + .4 * sin(p.x * 60. + uSeed));
    col += uCol * (rim * .9 + body + canals + margin * .6) + uCol2 * g * .5 * inside;
  }
  // Tentacles: thin threads from the margin, waves travelling down them.
  float yy = yb - p.y;                                  // distance below the margin
  if (yy > 0.){
    float acc = 0.;
    for (int i = 0; i < 9; i++){
      float fi = float(i);
      float h = hash11(fi * 7.3 + uSeed);
      float x0 = (fi / 8. * 2. - 1.) * rx * .9;
      float len = 2.2 + 1.8 * h;
      float wave = sin(yy * (2.6 + h) - uTime * (.9 + .3 * h) + fi * 1.7) * .14 * yy / (1. + yy * .5);
      float x = x0 * (1. - .12 * yy / len) + wave;
      float w = px * 1.2;
      float line = exp(-pow((p.x - x) / w, 2.)) * (1. - smoothstep(.0, len, yy));
      acc += line;
    }
    // Two oral arms near the middle: wider, frilly ribbons.
    for (int i = 0; i < 2; i++){
      float fi = float(i);
      float len = 1.9;
      float x = (fi - .5) * .22 + sin(yy * 1.8 - uTime * .6 + fi * 2.) * .1 * yy;
      float w = (.035 + .03 * sin(yy * 9. + fi * 3. - uTime * .7)) * (1. - .5 * yy / len);
      float rib = exp(-pow((p.x - x) / max(w, px), 2.)) * (1. - smoothstep(.2, len, yy));
      acc += rib * .3;
    }
    col += mix(uCol, uCol2, .35) * acc * .55;
  }
  gl_FragColor = vec4(col * uGain, 1.);
}`;

export function create({ seed = 0 } = {}) {
  const stage = createStage(seed);
  backdrop(stage, BACK);
  const rnd = seeded(seed + 11);

  // ---------- Marine snow and plankton ----------
  const SNOW = 900, PLANK = 260, N = SNOW + PLANK;
  const aR = new Float32Array(N * 4), aKind = new Float32Array(N);
  for (let i = 0; i < N; i++) {
    for (let k = 0; k < 4; k++) aR[i * 4 + k] = rnd();
    aKind[i] = i >= SNOW ? 1 : 0;
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(new Float32Array(N * 3), 3));
  geo.setAttribute('aR', new THREE.BufferAttribute(aR, 4));
  geo.setAttribute('aKind', new THREE.BufferAttribute(aKind, 1));
  const dots = new THREE.Points(geo, new THREE.ShaderMaterial({
    uniforms: { uTime: stage.common.uTime, uPx: stage.common.uPx, uRes: stage.common.uRes },
    vertexShader: DOT_VERT, fragmentShader: DOT_FRAG,
    transparent: true, depthTest: false, depthWrite: false, blending: THREE.AdditiveBlending,
  }));
  dots.frustumCulled = false;
  stage.scene.add(dots);

  // ---------- Jellyfish ----------
  const quad = new THREE.PlaneGeometry(1, 1);
  const jellies = [];
  const looks = [
    { r: 0.16, gain: 0.55, col: [0.30, 0.62, 1.0], col2: [0.75, 0.35, 1.0] },
    { r: 0.10, gain: 0.32, col: [0.25, 0.75, 0.95], col2: [0.55, 0.40, 1.0] },
    { r: 0.065, gain: 0.2, col: [0.30, 0.55, 1.0], col2: [0.70, 0.40, 0.95] },
  ];
  for (let i = 0; i < looks.length; i++) {
    const L = looks[i];
    const u = {
      uTime: stage.common.uTime, uPulse: { value: 0 }, uGain: { value: L.gain }, uSeed: { value: rnd() * 50 },
      uLinePx: { value: 0.01 }, uCol: { value: new THREE.Vector3(...L.col) }, uCol2: { value: new THREE.Vector3(...L.col2) },
    };
    const mesh = new THREE.Mesh(quad, new THREE.ShaderMaterial({
      uniforms: u, vertexShader: JELLY_VERT, fragmentShader: JELLY_FRAG,
      transparent: true, depthTest: false, depthWrite: false, blending: THREE.AdditiveBlending,
    }));
    mesh.frustumCulled = false;
    mesh.renderOrder = 5 - i;
    stage.scene.add(mesh);
    jellies.push({
      mesh, u, r: L.r,
      x: [-0.75, 0.95, 0.1][i] + (rnd() - 0.5) * 0.3, y: [-0.2, 0.25, -0.75][i] + (rnd() - 0.5) * 0.2,
      phase: rnd() * 10, period: 4.5 + rnd() * 2.5, sway: rnd() * 6,
      speed: 0.008 + 0.006 * (1 - i / looks.length),
    });
  }

  let aspect = 16 / 9, pxStage = 2 / 1080;
  function setSize(w, h) {
    stage.setSize(w, h);
    aspect = w / h;
    pxStage = 2 / h;
  }

  return {
    scene: stage.scene,
    camera: stage.camera,
    budget: 2.1e6,
    look: { exposure: 1.3, purkinje: 0.2 },
    setSize,
    update(t, dt) {
      stage.common.uTime.value = t;
      for (const j of jellies) {
        // Pulse: a quicker contraction, a slow relaxation; each stroke lifts the jelly a little.
        const ph = ((t + j.phase) % j.period) / j.period;
        const pulse = ph < 0.3 ? Math.sin((ph / 0.3) * Math.PI * 0.5) : Math.cos(((ph - 0.3) / 0.7) * Math.PI * 0.5);
        j.u.uPulse.value = pulse * pulse;
        const thrust = ph < 0.35 ? 2.2 : 0.55;
        j.y += dt * j.speed * thrust;
        j.x += dt * (0.004 * Math.sin(t * 0.03 + j.sway));
        if (j.y - j.r * 4.4 > 1.15) {
          // Gone off the top: come back in from below somewhere else.
          j.y = -1.15 - j.r;
          j.x = (Math.sin(t * 0.37 + j.sway * 3.1) * 0.8) * aspect;
        }
        const tilt = 0.12 * Math.sin(t * 0.05 + j.sway);
        // The quad is the bell (radius r) plus its tentacles: 2r wide, 2r * 2.6 tall, centred so
        // the bell sits near its top.
        const w = j.r * 2.1, h = w * 2.6;
        j.mesh.scale.set(w, h, 1);
        j.mesh.rotation.z = tilt;
        // The bell's centre sits (0.5 - 1.2 / 5.46) of the quad's height above the quad's centre.
        const off = (0.5 - 1.2 / 5.46) * h;
        j.mesh.position.set(j.x + Math.sin(tilt) * off, j.y - Math.cos(tilt) * off, 0);
        j.u.uLinePx.value = pxStage / j.r;
      }
    },
    dispose() { stage.dispose(); quad.dispose(); },
  };
}
