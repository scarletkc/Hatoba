#include "sky.h"
#include "water.h"

struct Scene{
    float time;
    Ocean ocean;
    Texture command;
    Weather sky;
    Camera cam;
    Scene(float t,Swell* waves,float* glyphs):time(t),ocean{waves,t},command{glyphs,2400,384},sky{.28f,0},cam({-1+.55f*t,1.08f+.042f*t,2-2.6f*t},{0,1.64f,14},1.87f){}
    V trace(V o,V r,bool mirror)const{
        V env=sky.sky(r,time);
        if(r.z<.05f||o.z>=14)return env;
        V p=o+((14-o.z)/r.z)*r;
        float x=p.x,y=p.y-2.23f;
        int typed=int(9.999f*ss(.62f,2.38f,time));
        float center=.80f*typed,shift=.35f+3.56f*ss(.62f,2.45f,time);
        float glyph=command.sample((x+shift)/8.f,(.64f-y)/1.28f);
        if(x+shift<center&&glyph>.01f)return V(2.0f,2.9f,3.9f)*glyph;
        float dx=x+shift-center-.35f;
        float blink=1-.9f*gaussian((time-.59f)*22)-.93f*gaussian((time-2.97f)*28);
        float d=max(abs(dx)-.24f,abs(y)-.63f);
        V emission=V(1,.122f,.013f)*blink;
        if(d<0)return emission*4.8f;
        return env+emission*(.18f*glow(d*3)+.033f*glow(d*.76f));
    }
    V color(V r)const{
        V o=cam.eye;
        if(r.y>=0)return trace(o,r,false);
        float t=ocean.trace(o,r);
        V p=o+t*r;
        float crest;
        V n=ocean.normal(p,t,crest);
        V bounce=reflect(r,n);
        bounce.y=abs(bounce.y);
        float edge=1-sat(abs(dot(r,n)));
        float fres=.065f+.91f*sq(sq(edge))*edge;
        V refl=trace(p,bounce,true);
        V water=mix(V(.003f,.015f,.026f),V(.016f,.092f,.119f),ss(-.2f,.44f,crest));
        V col=mix(water,refl,fres);
        col+=V(.14f,.21f,.25f)*ss(.36f,.6f,crest);
        if(t>22){
            V fog=sky.sky({r.x,.001f,r.z},time);
            col=mix(col,fog,ss(22,160,t)*.96f);
        }
        return col;
    }
};
extern "C" void frame(float t,int w,int h,Swell* waves,float* glyphs,V* dst){
    static bool start=(terrain(),true);
    Scene sc(t,waves,glyphs);
    #pragma omp parallel for schedule(dynamic,4)
    for(int j=0;j<h;j++)for(int i=0;i<w;i++){
        V d=sc.cam.ray((2*i+1.f-w)/w,(h-2*j-1.f)/w);
        float x=(2*i+1.f-w)/w,y=(h-2*j-1.f)/w;
        V col=sc.color(d);
        if(d.y<0&&d.y>-.145f&&w>=1500){
            V b=sc.color(sc.cam.ray(x+.86f/w,y+.92f/w));
            col=(col+b)*.5f;
        }
        dst[j*w+i]=col*(1-.31f*x*x-.95f*y*y);

    }
}
