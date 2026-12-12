package types;
 typedef struct packed {logic valid;logic [2:0] tag;logic [3:0] data;} packet;
endpackage
interface link #(parameter N=2)(input logic gate);
 import types::*;
 packet payload [0:N-1];
 wire [3:0] resp [0:N-1];
 modport sink(input gate,payload,output resp);
endinterface
module engine(link.sink port);
 for(genvar k=0;k<2;k++)begin:slot
  assign port.resp[k]=(port.gate && port.payload[k].valid) ?
     (port.payload[k].data ^ {1'b0,port.payload[k].tag}) : 4'h0;
 end
endmodule
module fabric(input wire [31:0] data,input wire [1:0] en,output wire [15:0] y);
 link #(.N(2)) links[0:1](en);
 for(genvar i=0;i<2;i++)begin:channel
  engine u(links[i]);
  for(genvar j=0;j<2;j++) begin:item
   assign links[i].payload[j]=data[16*i+8*j+:8];
   assign y[8*i+4*j+:4]=links[i].resp[j];
  end
 end
endmodule
