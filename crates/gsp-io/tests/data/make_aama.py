# Written with ezdxf, so the reader is tested against another program's output.
import ezdxf, math
from ezdxf.enums import TextEntityAlignment
doc=ezdxf.new("R12",units=0); msp=doc.modelspace()
def text(b,l,s,p): b.add_text(s,height=5,dxfattribs={"layer":l}).set_placement(p)
def arc(c,r,a,z,n): return [(c[0]+r*math.cos(math.radians(a+(z-a)*i/n)),c[1]+r*math.sin(math.radians(a+(z-a)*i/n))) for i in range(n+1)]
# Half front: fold along x=0, neck a quarter circle, armhole a quarter circle.
neck=arc((0,700),80,-90,0,24)              # (0,620) -> (80,700)
hole=arc((250,680),50+0,180,270,24)        # (200,680) -> (250,630)
sew=[(0,0),(250,0)]+hole[::-1]+[(200,680)]+neck[::-1]
sew=[p for i,p in enumerate(sew) if i==0 or math.dist(p,sew[i-1])>1e-6]
b=doc.blocks.new("FRONT_M")
for s in ["Piece Name: Front","Size: M","Quantity: 1","Units: METRIC"]: text(b,"1",s,(20,300))
b.add_polyline2d(sew,close=True,dxfattribs={"layer":"14"})
b.add_line((0,0),(0,620),dxfattribs={"layer":"6"})
b.add_line((100,100),(100,500),dxfattribs={"layer":"7"})
b.add_point((250,300),dxfattribs={"layer":"4"})
b.add_line((40,200),(120,200),dxfattribs={"layer":"8"})
# Sleeve: cut line only, drawn as separate open runs, first edge a true arc via bulge.
b=doc.blocks.new("SLEEVE_M")
text(b,"1","Piece Name: Sleeve",(20,50)); text(b,"1","Size: M",(20,40))
b.add_polyline2d([(0,0),(300,0)],dxfattribs={"layer":"1"})
b.add_line((300,150),(300,0),dxfattribs={"layer":"1"})
pl=b.add_polyline2d([(300,150,0,0,0.5),(0,150)],format="xyseb",dxfattribs={"layer":"1"})
b.add_line((0,150),(0,0),dxfattribs={"layer":"1"})
b.add_line((20,75),(280,75),dxfattribs={"layer":"7"})
for n in ["FRONT_M","SLEEVE_M"]: msp.add_blockref(n,(0,0))
doc.saveas("crates/gsp-io/tests/data/aama.dxf")
