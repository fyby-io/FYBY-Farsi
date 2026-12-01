precision highp float;

uniform vec2 u_resolution;
uniform vec2 u_size;
uniform vec2 u_pointer;

// The photograph supplies the surface, patina and engraving. Only light on the
// turned edge is synthesized, using the normal of a rounded rectangular lip.
float edgeDistance(vec2 p, vec2 halfSize, float r) {
  vec2 q = abs(p) - halfSize + r;
  return r - length(max(q, 0.)) - min(max(q.x, q.y), 0.);
}

void main() {
  vec2 uv = gl_FragCoord.xy / u_resolution;
  vec2 p = (uv - .5) * u_size;
  vec2 h = u_size * .5;
  float radius = min(14., h.x * .23);
  float d = edgeDistance(p, h, radius);
  vec2 gradient = vec2(edgeDistance(p + vec2(.5, 0.), h, radius) - d,
                       edgeDistance(p + vec2(0., .5), h, radius) - d) * 2.;
  float lip = 1. - smoothstep(.2, 3.8, d);
  vec3 normal = normalize(vec3(gradient * lip, 1.));
  vec3 light = normalize(vec3(-.6, .8, .72) + vec3((u_pointer - .5) * .72, 0.));
  vec3 halfVector = normalize(light + vec3(0., 0., 1.));
  float glint = pow(max(dot(normal, halfVector), 0.), ROUGHNESS_POWER);
  float fresnel = .15 + .85 * pow(1. - normal.z, 3.);
  float edgeLight = lip * glint * (.12 + fresnel * .42);

  // A soft window reflection crosses the plate with a few percent opacity.
  float windowX = uv.x * .85 + uv.y * .3 - .5 - .25 * (u_pointer.x - .5);
  float reflectedWindow = exp(-18. * windowX * windowX) * FIELD_REFLECTION;
  gl_FragColor = vec4(REFLECTION_TINT, edgeLight + reflectedWindow);
}
