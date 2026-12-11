// The pictures Nightfall can show on the PC's monitors instead of turning them off
// (screen.html?scene=ID). Data only: no imports, no side effects, so the phone page can import
// this list for its picker. screen.js loads the scene code itself.
export const SCREEN_SCENES = [
  { id: 'aurora', name: 'Aurora', line: 'Northern lights over a snowy ridge' },
  { id: 'embers', name: 'Embers', line: 'Sparks drifting up from a low fire' },
  { id: 'abyss', name: 'Deep sea', line: 'Jellyfish glowing in the dark' },
  { id: 'rain', name: 'Rain', line: 'Rain on the glass, city lights beyond' },
  { id: 'lake', name: 'Lake', line: 'A dark cabin across still water' },
  { id: 'coast', name: 'Lighthouse', line: 'A beam turning over the sea' },
  { id: 'dunes', name: 'Desert', line: 'Dunes under the clearest sky' },
];

export const DEFAULT_SCREEN_SCENE = SCREEN_SCENES[0].id;
export const screenSceneById = (id) => SCREEN_SCENES.find((s) => s.id === id) || SCREEN_SCENES[0];
