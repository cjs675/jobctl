// Project the twisted ribbon from src/ui/motion.rs as a grid of terminal dots.
const canvas = document.querySelector<HTMLCanvasElement>('.banner canvas')!;
const control = document.querySelector<HTMLButtonElement>('#motion')!;
const reduced = matchMedia('(prefers-reduced-motion: reduce)');

function start(gl: WebGL2RenderingContext) {
  const program = gl.createProgram()!;
  function attach(type: number, source: string) {
    const shader = gl.createShader(type)!;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
    gl.deleteShader(shader);
  }
  const rows = 21;
  attach(gl.VERTEX_SHADER, `#version 300 es
    uniform float t, density, columns;
    uniform vec3 accent, bright;
    out vec4 color;
    void main() {
      // Stagger neighboring rows so the ribbon stays stippled at narrow widths.
      const int rows = ${rows};
      float row = float(gl_VertexID % rows);
      float u = (float(gl_VertexID / rows) + .5 * mod(row, 2.)) / columns;
      float s = 2.*row / float(rows - 1) - 1.;
      float center = .43 * sin(8.*u - t) + .14 * cos(13.*u + .7*t);
      float twist = 9.8*u + .6*t;
      float bend = (1. - s*s) * .36;
      float z = s*cos(twist) - bend*sin(twist);
      float y = center + .42*(s*sin(twist) + bend*cos(twist))/(1.12 - z*.12);
      float fade = smoothstep(0., .16, min(u, 1.-u));
      vec3 hue = mix(bright, accent, smoothstep(-.85,.75, .8*sin(6.*u - t*.3) + .55*s));
      color = vec4(hue, (.58 + .32*z) * fade);
      gl_Position = vec4(2.*u - 1., y, 0., 1.);
      gl_PointSize = density * (1.85 + z*.45);
    }`);
  attach(gl.FRAGMENT_SHADER, `#version 300 es
    precision mediump float;
    in vec4 color;
    out vec4 frag;
    void main() {
      float a = color.a * (1. - smoothstep(.32,.5,length(gl_PointCoord-.5)));
      frag = vec4(color.rgb*a,a);
    }`);
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return;
  gl.useProgram(program);
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  const time = gl.getUniformLocation(program, 't');
  let columns = 0;
  let elapsed = 1.1;
  let visible = false;
  let paused = reduced.matches;
  let timer: number | undefined;
  function draw() {
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.uniform1f(time, elapsed);
    gl.drawArrays(gl.POINTS, 0, (columns + 1) * rows);
  }
  function colors() {
    const css = getComputedStyle(canvas);
    for (const name of ['accent', 'bright']) {
      const value = css.getPropertyValue('--' + name).trim();
      const rgb = value.slice(1).match(/../g)!.map(c => parseInt(c, 16) / 255);
      gl.uniform3fv(gl.getUniformLocation(program, name), rgb);
    }
    draw();
  }
  function update() {
    clearInterval(timer);
    control.classList.toggle('paused', paused);
    control.title = paused ? 'Play animation' : 'Pause animation';
    control.setAttribute('aria-label', control.title);
    if (visible && !paused && !document.hidden) {
      timer = window.setInterval(() => { elapsed += .025; draw(); }, 50);
    }
  }
  new ResizeObserver(() => {
    const density = Math.min(window.devicePixelRatio, 2);
    canvas.width = Math.round(canvas.clientWidth * density);
    canvas.height = Math.round(canvas.clientHeight * density);
    columns = Math.max(1, Math.round(canvas.clientWidth / 3));
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform1f(gl.getUniformLocation(program, 'columns'), columns);
    gl.uniform1f(gl.getUniformLocation(program, 'density'), density);
    colors();
  }).observe(canvas);
  new MutationObserver(colors).observe(document.documentElement, {attributeFilter: ['data-theme']});
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    update();
  }).observe(canvas);
  document.addEventListener('visibilitychange', update);
  reduced.onchange = () => { paused = reduced.matches; update(); };
  control.onclick = () => { paused = !paused; update(); };
  control.hidden = false;
}

const gl = canvas.getContext('webgl2', { antialias: false, depth: false });
if (gl) start(gl);
