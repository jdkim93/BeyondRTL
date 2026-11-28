# UART16550 전체 계층 예제

**File → Open UART16550 example** 또는 **File → Open folder… → examples/uart16550/view**로 연다. 왼쪽 프로젝트 트리 상단의 하위 인스턴스 링크를 클릭한다. **← Parent**를 누르면 이전 화면과 선택으로 돌아간다.

| 인스턴스 경로 | 설계 내용 | 표시 블록 | 연결 |
|---|---|---:|---:|
| uart_top | Wishbone 인터페이스·레지스터·디버그 | 5 | 39 |
| → regs | 레지스터·인터럽트·수신부·송신부 | 248 | 1,680 |
| → regs → receiver | 수신 제어 및 RX FIFO | 170 | 932 |
| → regs → receiver → fifo_rx | RX FIFO와 오류 상태 | 237 | 1,221 |
| → regs → receiver → fifo_rx → rfifo | RAM 내부 조합·순차 로직 | 305 | 883 |
| → regs → transmitter | 송신 제어 및 TX FIFO | 103 | 488 |
| → regs → transmitter → fifo_tx | TX FIFO | 41 | 226 |
| → regs → transmitter → fifo_tx → tfifo | 같은 RAM 정의의 별도 인스턴스 | 305 | 883 |

보이는 블록 수에는 입출력 경계와 상수 공급원이 포함된다. RAM은 Yosys로 전개한 기본 설정의 16×8 메모리로, 순차 셀 128개를 포함한다. 전체 보기에서 마우스 휠로 원하는 블록 주변을 확대하면 포트 이름을 읽을 수 있다.

원본은 OpenCores의 [UART16550 고정 커밋](https://github.com/freecores/uart16550/tree/2b0ad80d0968f201f95506854ad769c8a44abe2b/rtl/verilog)이다. `rtl/`에 원본 합성 RTL과 헤더 12개 및 파일별 저작권 고지를 보존했다. `netlist.json`과 `view/project.json`은 원본의 기본 구성에서 생성했다. 테스트벤치·보드 환경은 포함 범위 밖이다.

## 재현

Git에는 미리 생성한 도면과 넷리스트를 포함한다. 원본 RTL로 재전개하려면 위 고정 커밋의 `rtl/verilog/` 파일을 이 폴더의 `rtl/`에 복사한다.

저장소 루트에서 Yosys로 실행한다. `memory`가 내부 RAM을 셀로 전개하고, 모듈 계층은 유지한다. `delete t:$print`는 시뮬레이션 메시지 두 개를 제외한다. 원본이 암시적으로 선언한 rf_overrun과 rf_push_pulse 등의 경고가 발생하며 `check -assert`는 통과한다.

```powershell
yowasp-yosys -s examples/uart16550/import.ys
cargo test --release --locked full_uart -- --nocapture
```

넷리스트를 다시 가져올 때는 **File → Import RTL netlist…**에서 `netlist.json`을 선택한 뒤 `uart_top`을 연다. 준비된 프로젝트를 열 때는 Yosys가 필요 없다.
