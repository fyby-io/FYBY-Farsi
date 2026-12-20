import { useEffect, useRef } from 'react';

const vertexSource = `
  attribute vec2 a_position;
  void main() { gl_Position = vec4(a_position, 0.0, 1.0); }
`;

function linkMaterial(gl: WebGLRenderingContext, fragment: string) {
  const program = gl.createProgram();
  if (!program) return null;
  for (const [kind, source] of [
    [gl.VERTEX_SHADER, vertexSource],
    [gl.FRAGMENT_SHADER, fragment],
  ] as const) {
    const shader = gl.createShader(kind);
    if (shader) {
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      gl.deleteShader(shader);
    }
  }
  gl.bindAttribLocation(program, 0, 'a_position');
  gl.linkProgram(program);
  if (gl.getProgramParameter(program, gl.LINK_STATUS)) return program;
  gl.deleteProgram(program);
  return null;
}

export interface MaterialTexture {
  uniform: string;
  url: string;
}

const noTextures: readonly MaterialTexture[] = [];

function attachMaterial(
  canvas: HTMLCanvasElement,
  gl: WebGLRenderingContext,
  fragment: string,
  textures: readonly MaterialTexture[],
) {
  let program: WebGLProgram | null = null;
  let triangle: WebGLBuffer | null = null;
  let resolution: WebGLUniformLocation | null = null;
  let size: WebGLUniformLocation | null = null;
  let pointer: WebGLUniformLocation | null = null;
  let light: WebGLUniformLocation | null = null;
  let repeatSize: WebGLUniformLocation | null = null;
  let samplers: WebGLTexture[] = [];
  let uploaded = false;
  let generation = 0;
  let raf = 0;
  let timer = 0;
  let lastDraw = 0;
  let position: { x: number; y: number } | null = null;
  const motion = matchMedia(
    '(hover: hover) and (pointer: fine) and (prefers-reduced-motion: no-preference)',
  );
  const maxSide = Math.min(4096, gl.getParameter(gl.MAX_RENDERBUFFER_SIZE));

  function draw() {
    raf = 0;
    if (!program || !uploaded || document.hidden) return;
    const box = canvas.getBoundingClientRect();
    if (box.width < 1 || box.height < 1) return;
    const scale = Math.min(
      devicePixelRatio || 1,
      1.25,
      maxSide / Math.max(box.width, box.height),
      Math.sqrt(1_200_000 / (box.width * box.height)),
    );
    const w = Math.max(1, Math.floor(box.width * scale));
    const h = Math.max(1, Math.floor(box.height * scale));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    const inside =
      motion.matches &&
      position &&
      position.x >= box.left &&
      position.x <= box.right &&
      position.y >= box.top &&
      position.y <= box.bottom;
    gl.viewport(0, 0, w, h);
    gl.uniform2f(resolution, w, h);
    gl.uniform2f(size, box.width, box.height);
    if (repeatSize) {
      const style = getComputedStyle(canvas);
      // CSS backgrounds repeat in the unscaled content box. Match their
      // phase when a material preview or its ancestor has CSS zoom/scale.
      const layoutWidth = parseFloat(style.width) || box.width;
      const layoutHeight = parseFloat(style.height) || box.height;
      const repeatX = parseFloat(style.getPropertyValue('--material-repeat-x')) || layoutWidth;
      const repeatY = parseFloat(style.getPropertyValue('--material-repeat-y')) || layoutHeight;
      gl.uniform2f(
        repeatSize,
        (repeatX * box.width) / layoutWidth,
        (repeatY * box.height) / layoutHeight,
      );
    }
    gl.uniform2f(
      pointer,
      inside && position ? (position.x - box.left) / box.width : 0.5,
      inside && position ? 1 - (position.y - box.top) / box.height : 0.5,
    );
    gl.uniform1f(light, document.documentElement.classList.contains('light') ? 1 : 0);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    canvas.dataset.ready = 'true';
    canvas.style.visibility = 'visible';
    lastDraw = performance.now();
  }
  function schedule() {
    if (!raf && program && uploaded && !document.hidden) raf = requestAnimationFrame(draw);
  }
  function move(event: PointerEvent) {
    if (!pointer || !motion.matches || event.pointerType === 'touch') return;
    const box = canvas.getBoundingClientRect();
    const inside =
      event.clientX >= box.left &&
      event.clientX <= box.right &&
      event.clientY >= box.top &&
      event.clientY <= box.bottom;
    if (!inside && !position) return;
    position = inside ? { x: event.clientX, y: event.clientY } : null;
    // Limit pointer relighting to 15 Hz. A resting material schedules no work.
    if (!timer)
      timer = window.setTimeout(
        () => {
          timer = 0;
          schedule();
        },
        Math.max(0, 67 - (performance.now() - lastDraw)),
      );
  }
  function resetPointer() {
    position = null;
    schedule();
  }
  function cancelDraw() {
    cancelAnimationFrame(raf);
    clearTimeout(timer);
    raf = timer = 0;
  }
  function release() {
    generation++;
    uploaded = false;
    samplers.forEach((t) => {
      gl.deleteTexture(t);
    });
    samplers = [];
    gl.deleteBuffer(triangle);
    gl.deleteProgram(program);
    program = triangle = null;
    delete canvas.dataset.ready;
    canvas.style.visibility = 'hidden';
  }
  async function loadTextures() {
    const current = generation;
    try {
      const images = await Promise.all(
        textures.map(async ({ url }) => {
          const img = new Image();
          img.src = url;
          await img.decode();
          return img;
        }),
      );
      if (current !== generation || !program || gl.isContextLost()) return;
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
      gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      for (const [i, image] of images.entries()) {
        const texture = gl.createTexture();
        if (!texture) {
          release();
          return;
        }
        samplers.push(texture);
        const name = textures[i].uniform;
        gl.activeTexture(gl.TEXTURE0 + i);
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
        gl.uniform1i(gl.getUniformLocation(program, name), i);
        gl.uniform2f(
          gl.getUniformLocation(program, name + 'Size'),
          image.naturalWidth,
          image.naturalHeight,
        );
      }
      if (gl.getError() !== gl.NO_ERROR) {
        release();
        return;
      }
      uploaded = true;
      schedule();
    } catch {
      if (current === generation) release();
    }
  }
  function setup() {
    program = linkMaterial(gl, fragment);
    if (!program) return false;
    triangle = gl.createBuffer();
    if (!triangle) {
      gl.deleteProgram(program);
      program = null;
      return false;
    }
    // biome-ignore lint/correctness/useHookAtTopLevel: WebGLRenderingContext.useProgram is a WebGL method, not a React hook
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, triangle);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    if (gl.getError() !== gl.NO_ERROR) {
      gl.deleteBuffer(triangle);
      gl.deleteProgram(program);
      triangle = program = null;
      return false;
    }
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    resolution = gl.getUniformLocation(program, 'u_resolution');
    size = gl.getUniformLocation(program, 'u_size');
    pointer = gl.getUniformLocation(program, 'u_pointer');
    light = gl.getUniformLocation(program, 'u_light');
    repeatSize = gl.getUniformLocation(program, 'u_repeatSize');
    if (textures.length) void loadTextures();
    else {
      uploaded = true;
      schedule();
    }
    return true;
  }
  function lose(event: Event) {
    event.preventDefault();
    cancelDraw();
    generation++;
    uploaded = false;
    samplers = [];
    program = triangle = null;
    delete canvas.dataset.ready;
    canvas.style.visibility = 'hidden';
  }
  function releaseDetachedCanvas() {
    // StrictMode reattaches effects to the same canvas during development.
    queueMicrotask(() => {
      if (!canvas.isConnected) gl.getExtension('WEBGL_lose_context')?.loseContext();
    });
  }
  if (!setup()) return releaseDetachedCanvas;
  const resize = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(schedule);
  resize?.observe(canvas);
  const theme = new MutationObserver(schedule);
  theme.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] });
  document.addEventListener('pointermove', move, { passive: true });
  document.addEventListener('pointerleave', resetPointer);
  document.addEventListener('visibilitychange', schedule);
  window.addEventListener('resize', schedule);
  window.addEventListener('blur', resetPointer);
  motion.addEventListener('change', resetPointer);
  canvas.addEventListener('webglcontextlost', lose);
  canvas.addEventListener('webglcontextrestored', setup);
  return () => {
    cancelDraw();
    resize?.disconnect();
    theme.disconnect();
    document.removeEventListener('pointermove', move);
    document.removeEventListener('pointerleave', resetPointer);
    document.removeEventListener('visibilitychange', schedule);
    window.removeEventListener('resize', schedule);
    window.removeEventListener('blur', resetPointer);
    motion.removeEventListener('change', resetPointer);
    canvas.removeEventListener('webglcontextlost', lose);
    canvas.removeEventListener('webglcontextrestored', setup);
    release();
    releaseDetachedCanvas();
  };
}

/**
 * A full-surface, event-driven WebGL 1 material. u_resolution and u_size give
 * drawing-buffer and CSS pixels. u_pointer uses bottom-left UV coordinates.
 * Optional textures use top-left image coordinates. A sampler named "surface"
 * receives its native dimensions in surfaceSize. u_repeatSize reads the
 * material's CSS repeat width and height in pixels.
 */
export function MaterialCanvas({
  fragment,
  className,
  textures = noTextures,
}: {
  fragment: string;
  className: string;
  textures?: readonly MaterialTexture[];
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas || typeof WebGLRenderingContext === 'undefined') return;
    const gl = canvas.getContext('webgl', {
      alpha: true,
      premultipliedAlpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      powerPreference: 'low-power',
    });
    if (!gl) return;

    return attachMaterial(canvas, gl, fragment, textures);
  }, [fragment, textures]);
  return (
    <canvas
      ref={ref}
      className={className}
      aria-hidden="true"
      tabIndex={-1}
      style={{ visibility: 'hidden' }}
    />
  );
}
