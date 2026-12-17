# UART16550 RTL Changes 실습

1. BeyondRTL에서 **Open Project**로 이 폴더를 연다.
2. **File → Import RTL…**에서 이 폴더의 `rtl/uart_top.v`를 선택한다. 기본 설정 그대로 `uart_top`을 가져온다.
3. **RTL Changes**에서 아래 네 항목을 클릭해 양쪽 값을 비교한다.

| 항목 | 현재 프로젝트 | RTL 적용 후 |
|---|---|---|
| `$inputs.review_enable` | 임시 입력 1비트 | 포트 삭제 |
| `$inputs.wb_adr_i` | 6비트 | 5비트 |
| `$outputs.int_o` | 연결 없음 | `regs.int_o` 연결 |
| `dbg.lsr` | `regs.lcr` 연결 | `regs.lsr` 연결 |

**Apply RTL to project**는 체크한 항목을 즉시 반영한다. **Keep project values**는 프로젝트 값을 유지하고 해당 항목을 **Kept**로 옮긴다. 두 동작 모두 **Ctrl+Z**로 되돌릴 수 있다. 반복 실습하려면 **Ctrl+S**로 저장하지 않고 닫은 뒤 다시 연다.

현재 엔진의 도면 구조를 기준으로 작성했다. 기존 UART 예제의 RDL과 노트를 옮겼으며, 두 동기화 FF의 개별 노트는 통합된 Logic Block에 모았다. 미연결 진단과 RTL 분석 경고는 변경 목록과 별도로 표시된다.

[기존 UART 예제](../uart16550/README.md) · [OpenCores UART16550 원본 RTL](https://github.com/freecores/uart16550/tree/2b0ad80d0968f201f95506854ad769c8a44abe2b/rtl/verilog) · [라이선스](COPYING.LESSER)
