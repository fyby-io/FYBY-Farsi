precision highp float;
uniform sampler2D u_studio;
uniform vec2 u_resolution;
uniform vec2 u_size;
uniform vec2 u_pointer;

// The turned lip and shallow crown reflect a photographed studio through the
// same black-chrome coating. Work in linear light until the final display map.
float insetDistance(vec2 p, vec2 halfExtent, float radius) {
  vec2 q = abs(p) - halfExtent + radius;
  return radius - length(max(q, 0.)) - min(max(q.x, q.y), 0.);
}
void main() {
  vec2 uv = gl_FragCoord.xy / u_resolution;
  vec2 xy = uv * 2. - 1.;
  vec2 halfExtent = u_size * .5;
  vec2 p = xy * halfExtent;
  float radius = min(14., halfExtent.x * .22);
  float d = insetDistance(p, halfExtent, radius);
  vec2 inward = vec2(insetDistance(p+vec2(.5,0.),halfExtent,radius)-d,
                     insetDistance(p+vec2(0.,.5),halfExtent,radius)-d)*2.;
  float rim = 1. - smoothstep(0., 5., d);
  vec3 normal = normalize(vec3(xy * vec2(.135,.069) - inward * rim * 1.6, 1.));
  vec3 view = normalize(vec3((u_pointer-.5)*vec2(.20,.10) - xy*vec2(.13,.10), 1.));
  vec3 ray = reflect(-view, normal);
  vec2 sky = vec2(fract(atan(ray.z,ray.x)/6.2831853 + .366),
                  clamp(acos(clamp(ray.y,-1.,1.))/3.14159265 - .094, 0., 1.));
  vec3 studio = exp2(texture2D(u_studio, sky).rgb * 8.) - 1.;
  float ndv = clamp(dot(normal,view), 0., 1.);
  vec3 f0 = vec3(.067,.078,.089);
  vec3 fresnel = f0 + (1.-f0) * pow(1.-ndv,5.);
  // Black chrome reflects the bright studio strips while keeping the face dark
  // enough to hold the conversation list. The turned lip catches more light.
  vec3 radiance = vec3(.0018,.0024,.003) + studio * fresnel * mix(.046,.15,rim);
  vec3 exposed = radiance/(1.+radiance);
  gl_FragColor = vec4(pow(exposed,vec3(1./2.2)),1.);
}
