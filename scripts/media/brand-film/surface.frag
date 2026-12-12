#version 330
uniform int material;
uniform float light;
uniform float time;
uniform vec3 tint;
uniform vec4 crop;
uniform sampler2D tex;
uniform sampler2D badge;
in vec3 world;
in vec3 pos;
in vec3 norm;
in vec2 uv;
out vec4 pixel;

float spot(float x, float width) {
    float p = x / width;
    return exp2(-p*p);
}

// Strip lights and black flags in the reflection, including the back of the set.
vec3 studio(vec3 r) {
    float x = r.x*.79+r.y*.54+.12*r.z;
    float y = r.y-.35*r.x;
    float a = light*.58;
    float p = x*cos(a)+r.z*sin(a);
    float q = y+.16*r.z+light*.12;
    vec3 blue=vec3(.16,.54,1.4);
    vec3 key=vec3(1.04,1.05,1.1);
    vec3 l = vec3(.025,.036,.067)+.08*(y+.9);
    l += key*(spot(p+.46,.07)*1.9+spot(p+.57,.011)*1.8+spot(p-.33,.17)*.78);
    l += blue*(spot(p-.71,.11)*1.31+spot(p-.9,.035)*2.);
    l += vec3(1.,.69,.48)*spot(q+.68,.058)*.9;
    l += vec3(.64,.68,1.)*spot(q-.45,.06)*.8;
    l += key*(spot(q-.7,.21)*1.04+spot(q+.27,.016)*1.52);
    return l;
}

vec3 crystal(vec3 n, vec3 v, vec3 refl, float edge) {
    vec3 bend=refract(-v,n,.65);
    float b=dot(bend,vec3(-.91,.2,.26));
    float a=pos.x*.58+.33*pos.y+b*3.6+light*.78;
    float w=sin(a*.95+pos.y*1.2)+.23*sin(a*2.);
    vec3 body = tint*(.34+.32*w+.17*sin(pos.x*1.3-light));
    body += vec3(.35,.19,.95)*spot(w+.65,.4);
    body += vec3(.19,.99,1.)*spot(w-.82,.21);
    body += vec3(1.,.54,.36)*spot(w-.48,.09)*.38;
    vec3 spectral=0.45+0.55*cos(vec3(0,2,4)+8.*n.x-5.*n.y+5.*b);
    return body+refl*(.11+edge*.76)+edge*(.2+spectral)*.53;
}

void main() {
    vec3 n=normalize(norm);
    vec3 v=normalize(vec3(0,0,24)-world);
    vec3 r=reflect(-v,n);
    float edge=1.-clamp(dot(n,v),0.,1.);
    vec3 col;
    if(material==0) {
        // Studio cyclorama.
        vec2 p=world.xy/vec2(8.,4.5);
        float key=spot(p.x-.58*p.y-.32*sin(light),.8);
        col=tint+vec3(.004,.011,.021)*key;
    } else if(material==1) {
        vec3 chrome=studio(r+pos*.041);
        float band=pos.x+.65*pos.y+light*2.;
        col=tint*(.26+.53*chrome+.21*sin(band*1.5)+.52*spot(band-.5,.34));
        col+=edge*chrome*.63;
    } else if(material==3) {
        vec2 st=crop.xy+uv*crop.zw;
        vec3 picture=texture(tex,st).rgb;
        col=picture*tint+studio(r)*(.006+.11*edge);
    } else if(material==4) {
        col=tint;
    } else if(material==5) {
        float d=length((pos.xy-.12)*vec2(.84,1.));
        vec2 stem=vec2(abs(pos.x)-.76,max(pos.y-.9,0.));
        float shade=spot(length(stem),.39)+spot(length(vec2(max(abs(pos.x)-.7,0.),pos.y+.1)),.32);
        col=vec3(.026,.076,.22)+vec3(.04,.15,.46)*spot(d-1.65,.75);
        col*=1.-.44*shade;
        col=col*.64+studio(r)*(.046+edge*.67)+vec3(.09,.27,.36)*edge;
    } else if(material==7) {
        vec2 p=pos.xy/1.17-vec2(.06,.04);
        float hook=length(p-clamp(p,vec2(.74,-.04),vec2(.74,.56)));
        float shaft=length(p-clamp(p,vec2(-.84,-.17),vec2(.61,-.17)));
        vec2 bend=p-vec2(.61,-.04);
        float corner=bend.x>0. && bend.y<0. ? abs(length(bend)-.13) : 1.;
        vec2 elbow=vec2(p.x+.84,abs(p.y+.17));
        float arrow=length(elbow-vec2(clamp(.5*(elbow.x+elbow.y),0.,.41)));
        float mark=1.-smoothstep(.067,.081,min(min(hook,shaft),min(arrow,corner)));
        vec3 spec=studio(r+pos*.083);
        col=vec3(.01,.17,.8)+vec3(.03,.45,.69)*(.5+pos.y*.32)
            +spec*(.12+edge*.5);
        col*=tint.x;
        col+=vec3(.3,.53,.82)*(tint.x-1.);
        col=mix(col,vec3(1.45),mark);
    } else if(material==8) {
        float satin=.32+.46*max(n.z,.0)+.23*pos.y;
        col=tint*satin+studio(r+pos*.036)*(.026+.11*edge);
    } else {
        vec3 liquid=crystal(n,v,studio(r),edge);
        vec2 st=.5+pos.xy*vec2(1,-1)*.21875;
        vec3 surface=texture(badge,st).rgb;
        col=surface+.23*liquid+.58*edge*studio(r);
    }
    if(time<2.5){
        float sweep = world.x*.65 + world.y*.54 + 4.3 - 6.8*time;
        float illumination = .09+.44*smoothstep(.01,1.7,time)+.62*spot(sweep,1.7);
        col = col*illumination+pow(abs(col),vec3(2.))*edge*.21;
    }
    pixel=vec4(max(vec3(0),col),24.-world.z);
}
