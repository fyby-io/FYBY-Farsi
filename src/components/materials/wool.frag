precision highp float;

uniform vec2 u_resolution;
uniform vec2 u_size;
uniform vec2 u_repeatSize;
uniform vec2 u_pointer;
uniform sampler2D u_photo;
uniform sampler2D u_relief;

// The RGB map encodes two signed slopes and the local tangent of the Gabbeh's
// photographed nap. Its texels coincide with those of the color photograph.
vec3 linearize(vec3 c) {
  return mix(c / 12.92, pow((c + .055) / 1.055, vec3(2.4)), step(.04045, c));
}

vec3 encode(vec3 c) {
  return mix(c * 12.92, 1.055 * pow(max(c, vec3(0.)), vec3(1. / 2.4)) - .055, step(.0031308, c));
}

void main() {
  vec2 screen = gl_FragCoord.xy / u_resolution;
  vec2 topLeft = vec2(screen.x, 1. - screen.y) * u_size;
  vec2 uv = fract(topLeft / u_repeatSize);
  vec3 photo = texture2D(u_photo, uv).rgb;
  vec3 base = linearize(photo);
  vec3 chart = 2. * texture2D(u_relief, uv).rgb - 1.;
  vec2 slope = .93 * chart.rg;
  vec3 normal = normalize(vec3(slope, 1.));
  vec2 nap = vec2(sqrt(max(0., 1. - chart.b * chart.b)), chart.b);
  vec3 tangent = normalize(vec3(nap, -dot(nap, slope)));

  vec2 mouse = vec2(u_pointer.x - .5, .5 - u_pointer.y);
#ifdef NATURAL_LIGHT
  vec3 light = normalize(vec3(.52 + .55 * mouse.x, -.40 + .43 * mouse.y, .75));
  vec3 lamp = vec3(1., .998, .99);
  vec3 fill = vec3(.28, .29, .31);
  float key = .97;
  float shine = .0013;
  float blackLevel = .00715;
  float exposure = .77;
#else
  vec3 light = normalize(vec3(-.84 + .88 * mouse.x, -.34 + .68 * mouse.y, .39));
  vec3 lamp = vec3(1., .96, .90);
  vec3 fill = vec3(.50, .52, .55);
  float key = 1.39;
  float shine = .0034;
  float blackLevel = .0041;
  float exposure = .78;
#endif
#ifdef UNDYED_WOOL
  // Preserve the photographed knot-to-knot fibre density and the relief map.
  // The lighter yarn admits a stronger diffuse fill from neighbouring tufts.
  float density = dot(photo, vec3(.2126, .7152, .0722));
  float yarn = .5 + .5 * clamp(2. * log(max(density, .005) / .0863), -1., 1.);
  base = linearize(mix(vec3(.813, .753, .640), vec3(.994, .971, .910), yarn));
#ifdef NATURAL_LIGHT
  fill = vec3(.90);
  key = .15;
#else
  fill = vec3(.83);
  key = .32;
#endif
  shine = .001;
  blackLevel = 0.;
  exposure = 1.;
#endif
  float facing = max(0., dot(normal, light));
  vec3 halfVector = normalize(light + vec3(0., 0., 1.));
  float tangentLight = dot(tangent, halfVector);
  float fiberSheen = pow(max(0., 1. - tangentLight * tangentLight), 6.);
  float litFiber = smoothstep(.02, .7, facing) * fiberSheen;
  vec3 radiance = base * (fill + key * facing * lamp) + shine * litFiber * lamp;
  vec3 shadow = radiance - blackLevel;
  radiance = exposure * .5 * (shadow + sqrt(shadow * shadow + .0012 * .0012));
  radiance = max(radiance + vec3(.00050, -.00003, -.00010), vec3(0.));
  gl_FragColor = vec4(encode(radiance), 1.);
}
