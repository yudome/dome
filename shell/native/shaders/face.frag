#version 440
layout(location = 0) in vec2 p;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
	mat4 qt_Matrix;
	float qt_Opacity;
	float t;
	float voice;
	float open;
	float px;
	float zoom;
	float small;
	float own;
	vec4 wa;
	vec4 wb;
	vec2 look;
	vec2 drift;
	vec4 say;
	vec4 top;
	vec4 low;
	vec4 spot;
	vec4 dark;
};

mat2 rot(float a){return mat2(cos(a),-sin(a),sin(a),cos(a));}
float ink(float d){return smoothstep(px,-px,d);}
float join(float a,float b,float k){float h=max(k-abs(a-b),0.)/k;return min(a,b)-h*h*k*.25;}
vec4 over(vec4 o,vec3 c,float a){return vec4(c*a+o.rgb*(1.-a),a+o.a*(1.-a));}
float box(vec2 q,vec2 h,float r){vec2 e=abs(q)-h+r;return length(max(e,0.))+min(max(e.x,e.y),0.)-r;}
float pill(vec2 q,vec2 h){return box(q,h,min(h.x,h.y));}
float oval(vec2 q,vec2 h){float a=length(q/h),b=length(q/(h*h));return a*(a-1.)/max(b,.001);}
void edge(vec2 q,vec2 a,vec2 b,inout float d,inout float s){
	vec2 e=b-a,v=q-a,u=v-e*clamp(dot(v,e)/dot(e,e),0.,1.);
	d=min(d,dot(u,u));
	bool x=q.y>=a.y,y=q.y<b.y,z=e.x*v.y>e.y*v.x;
	if((x&&y&&z)||(!x&&!y&&!z))s=-s;
}
float pointer(vec2 q){
	vec2 a=vec2(-.115,.19),b=vec2(-.115,-.115),c=vec2(-.047,-.058),e=vec2(.004,-.175),f=vec2(.058,-.15),g=vec2(.009,-.036),h=vec2(.1,-.03);
	float d=1.,s=1.;
	edge(q,a,b,d,s);edge(q,b,c,d,s);edge(q,c,e,d,s);edge(q,e,f,d,s);edge(q,f,g,d,s);edge(q,g,h,d,s);edge(q,h,a,d,s);
	return s*sqrt(d)-.026;
}
float gon(vec2 q){
	float n=1.2566371,a=mod(atan(q.x,q.y)+n*.5,n)-n*.5,l=length(q);
	vec2 v=vec2(l*sin(a),l*cos(a));
	v=vec2(abs(v.x),v.y);
	vec2 c=vec2(0.,.35),m=vec2(sin(n),cos(n))*.35,u=m-c,k=v-c;
	float h=clamp(dot(k,u)/dot(u,u),0.,1.),side=u.x*k.y-u.y*k.x;
	return length(k-u*h)*sign(side)-.145;
}
float skin(vec2 q){
	float a=atan(q.y,q.x),l=length(q);
	float round_=oval(q,vec2(.462,.468)+.006*vec2(sin(t*1.6),-sin(t*1.6)));
	float d=wa.x*round_+wb.z*(l-.462);
	d+=wa.y*(l-.46-.05*voice*sin(a*5.-t*5.)-.034*voice*sin(a*3.+t*7.)-.008*sin(a*3.+t*1.3));
	d+=wa.z*(l-.445-.036*sin(a*3.+t*2.2)-.024*sin(a*2.-t*2.9));
	d+=wa.w*gon(q*rot(t*1.9));
	if(wb.x>.001)d+=wb.x*join(box(q-vec2(0.,.055),vec2(.475,.375),.33),box((q-vec2(-.235,-.31))*rot(-.62),vec2(.062,.17),.055),.13);
	if(wb.y>.001)d+=wb.y*(-join(-oval(q-vec2(0.,-.13),vec2(.5,.39)),q.y+.41,.14));
	d+=wb.w*box(q,vec2(.445),.175);
	return d;
}
float smile(vec2 c,float r,float k){return (c.y>0.?abs(length(c)-r):length(vec2(abs(c.x)-r,c.y)))-k;}
float eyes(vec2 q){
	vec2 o=q-look*.055;
	float s=sign(o.x),fat=small*.012,x=abs(o.x);
	float d=wa.x*pill(vec2(x-.165,o.y-.03),vec2(.096,.185*open));
	d+=wa.y*pill(vec2(x-.172,o.y-.03),vec2(.09,(.142+voice*.035)*open));
	vec2 c;
	vec2 roll=vec2(cos(t*2.4),sin(t*2.4))*vec2(.055,.05);
	vec2 e=vec2(abs(q.x-roll.x)-.165,q.y-.06-roll.y);
	d+=wa.z*oval(e,vec2(.122,.122*mix(.12,1.,open)));
	float scan=sin(t*2.7);
	c=vec2(abs(q.x-.07*scan)-.17,q.y-.02);
	float lid=max(length(c)-.118,dot(c,normalize(vec2(.05,1.)))-.052);
	d+=wa.w*lid;
	d+=wb.x*pill(vec2(x-.165,o.y-.07-s*.026),vec2(.08,(.128+s*.026)*open));
	d+=wb.y*pill(vec2(x-.175,o.y+.1)*rot(.5),vec2(.1,.04));
	vec2 m=vec2(q.x,q.y+.075);
	float grin=max(length(m*vec2(.86,1.))-.105,m.y)-.018;
	d+=wb.z*min(smile(vec2(x-.2,o.y-.045),.082,.033),grin);
	d+=wb.w*pointer((q-look*.06-vec2(.012,-.012))*rot(drift.x*.35)/1.32)*1.32;
	return d-fat;
}
void main(){
	vec2 q=p*zoom-look*vec2(.035,.02);
	float hop=abs(sin(t*4.6)),land=1.-smoothstep(0.,.45,hop);
	q=mix(q,vec2(q.x/(1.+.07*land-.03*hop),(q.y+.03-.05*hop)/(1.-.09*land+.03*hop)),wb.z);
	q=mix(q,q*rot(.09*sin(t*4.6)),wb.z);
	float d=skin(q),body=ink(d),e=eyes(q),big=1.-small;
	float shade=.3*exp(-max(skin(q+vec2(0.,.055)),0.)*11.)*smoothstep(1.,.75,length(p))*(1.-body)*step(.9,zoom);
	vec4 o=vec4(vec3(.02,.12,.16)*shade,shade);
	float tinted=clamp(wb.x*own+wb.y,0.,1.);
	float lift=smoothstep(-.34,.26,q.y+.05*sin(q.x*5.+t*.9));
	vec3 core=mix(low.rgb,top.rgb,lift);
	core=mix(core,spot.rgb,exp(-dot(q-vec2(.03,-.22),q-vec2(.03,-.22))*30.)*.6);
	vec3 hue=mix(say.rgb,vec3(1.,.36,.36),wb.y/max(.001,wb.x+wb.y));
	core=mix(core,mix(hue*vec3(.86,.88,.9),mix(hue,vec3(1.),.22),lift),tinted);
	float milk=smoothstep(-.235-.025*sin(q.x*6.+q.y*4.+t*.8),.012,d);
	vec3 ice=mix(core,mix(mix(top.rgb,vec3(1.),.86),mix(hue,vec3(1.),.84),tinted),pow(milk,1.7)*mix(1.,.8,small));
	o=over(o,ice,body);
	o=over(o,mix(mix(low.rgb,top.rgb,.25),hue*.7,tinted),smoothstep(.011,0.,abs(d+.005))*.7*big);
	vec2 ch=vec2(abs(q.x)-.31,q.y+.075)/vec2(.095,.062);
	o=over(o,vec3(1.,.42,.55),exp(-dot(ch,ch)*1.3)*.75*wb.z*body);
	vec3 dye=mix(mix(dark.rgb,mix(dark.rgb,low.rgb,.3),smoothstep(-.16,.2,q.y)),vec3(.04,.05,.1),tinted);
	o=over(o,dye,ink(e)*body);
	vec2 tg=(q-vec2(0.,-.185))/vec2(.07,.045);
	o=over(o,vec3(1.,.42,.5),smoothstep(1.1,.8,length(tg))*ink(e+.012)*wb.z*big);
	fragColor=o*qt_Opacity;
}
