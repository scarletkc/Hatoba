#version 330
uniform float time;
uniform mat4 model;
uniform float strength;
uniform float pixels;
uniform int mode;
out vec3 spectrum;
out float side;
const float TAU = 6.2831853;
vec3 fibre(float t,float r){
    float a=TAU*t;
    float s=r*2.-1.;
    float phase=time*1.2;
    if(mode==0){
        // A twisted bundle. Each strand closes on itself even as the twist travels.
        float fold=sin(3.*a+phase+s*.55)+.24*cos(5.*a-phase*1.12+s);
        float R=4.65+fold*1.05+1.5*s+sin(2.*a+phase+s*3.4)*.6;
        return vec3(R*cos(a),R*sin(a),1.95*sin(2.*a-phase+s*.94)+s*.87);
    }
    float p=(t-.5)*25.;
    float wave=sin(p*.4-phase+s*2.2);
    return vec3(p,1.24*wave+1.09*sin(.58*p+phase+s*2.4)+s*1.54,2.*cos(s*2.4+p*.28+phase));
}
void main(){
    float t=float(gl_VertexID/2)/400.;
    float r=float(gl_InstanceID)/223.;
    float id=float(gl_InstanceID);
    float a=t*TAU;
    vec3 w=(model*vec4(fibre(t,r),1)).xyz;
    vec3 next=(model*vec4(fibre(t+.0008,r),1)).xyz;
    float d=24.-w.z;
    vec2 along=normalize(next.xy/(24.-next.z)-w.xy/d);
    side=float(gl_VertexID%2)*2.-1.;
    float width=(.012+.016*r)*side;
    w.xy+=vec2(-along.y,along.x)*max(abs(width),10./pixels)*side;
    gl_Position=vec4(w.x*3.,w.y*(24./4.5),1.02*d-2.02,d);
    float streak=cos(2.*a-time*2.4+.88*sin(4.*a+r*4.)+3.*r);
    float n=fract(3184.23*sin(id*75.62));
    float k=pow(.5+.5*cos(a*3.+r*4.5-time*2.45),6.);
    vec3 blue=mix(vec3(.034,.1,.88),vec3(.06,.95,1.),k);
    vec3 amethyst=mix(vec3(.23,.036,1.),vec3(1.,.45,.8),r);
    vec3 c=mix(blue,amethyst,smoothstep(-.49,.84,sin(a+time+r*3.1)));
    c+=vec3(.75,.9,1.)*pow(.5+.5*streak,15.);
    float hot=.14+.52*pow(.5+.5*streak,3.);
    spectrum=c*(.37+n*n)*strength*hot*max(.26,1.+w.z*.097);
}
