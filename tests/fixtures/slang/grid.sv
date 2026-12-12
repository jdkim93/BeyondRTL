module unit #(parameter W=2,INV=0)(input wire [W-1:0] d,output wire [W-1:0] y);
 wire [W-1:0] pre,good;
 if (INV) begin:neg assign pre=~d;end
 else begin:pos assign pre=d;end
 real r; always_comb r=(|pre)?1.0:0.0;
 assign good=(r>0.5)?{W{1'b1}}:{W{1'b0}};
 assign y=good^pre;
endmodule
module mid #(parameter W=2,INV=0)(input [W-1:0] d,output [W-1:0] y);
 if(W>1) begin:active
  unit #(.W(W),.INV(INV)) leaf(.d(d),.y(y));
 end else begin:unused assign y=d;end
endmodule
module grid(input [29:0] data,output [29:0] result,output [2:0] tap);
 for(genvar i=0;i<2;i++) begin:bank
  for(genvar j=0;j<3;j++) begin:lane
   localparam W=2+i+j;
   localparam B=5*(3*i+j);
   mid #(.W(W),.INV((i+j)%2)) u(.d(data[B+:W]),.y(result[B+:W]));
   if(W<5) begin:pad assign result[B+4:B+W]='0;end
  end
 end
 assign tap={bank[1].lane[2].u.active.leaf.pre[4],bank[0].lane[1].u.active.leaf.pre[1],bank[1].lane[0].u.active.leaf.pre[0]};
endmodule
