# UART16550 설계 리뷰 예제

**File → Open Project**에서 이 폴더(`examples/uart16550`)를 선택한다. 저장된 도면과 레지스터 정보는 다른 도구를 설치하지 않아도 열린다. 최상위 모듈은 `uart_top`이다. 12개 인스턴스에 기능 노트 15개와 검증 노트 14개가 있다. 검증 노트는 시뮬레이션에서 확인할 조건과 관찰 지점을 설명한다.

## 처음 살펴볼 경로

| 인스턴스 | 살펴볼 내용 |
|---|---|
| `regs` | **F → 분주기 프로그래밍**에서 DLAB와 두 divisor latch의 참조를 누르면 주소와 비트 범위를 확인할 수 있다. |
| `wb_interface`, `dbg` | 바이트 레인으로 접근하는 SFR과 네 레인을 모두 선택해 읽는 32비트 디버그 워드를 비교한다. |
| `regs → i_uart_sync_flops` | 외부 RX 입력이 두 FF를 거쳐 수신기로 전달되는 도면을 연다. 두 FF 각각에도 노트가 있다. |
| `regs → receiver → fifo_rx → rfifo` | 수신 데이터 바이트가 저장되는 RAM과 부모 FIFO에서 별도로 관리하는 오류 비트를 따라간다. |
| `regs → transmitter → fifo_tx → tfifo` | 송신 대기열을 따라간다. RX와 같은 RAM 정의를 쓰지만 이 인스턴스에는 송신 순서와 포인터 순환을 다루는 노트가 붙어 있다. |

## 파일과 주소 맵

- `siliconworks/project.json`에 도면·연결·RDL 스냅샷·노트와 참조가 들어 있다.
- `rtl/`에는 원본 모듈 및 헤더 12개가 있다. 기본 구성은 32비트 Wishbone 버스를 사용한다.
- `rdl/uart16550.rdl`은 일반 바이트 레지스터와 32비트 디버그 레지스터를 기술한다. DLAB가 0이면 주소 0의 읽기는 RBR, 쓰기는 THR이다. 주소 2의 읽기는 IIR, 쓰기는 FCR이다. 이 코어에서 MCR의 일반 바이트 읽기는 0이며, 기록된 제어 비트는 DEBUG2에서 관찰한다.
- `rdl/divisor_bank.rdl`은 DLAB가 1일 때 주소 0과 1에서 보이는 DLL과 DLM을 기술한다. 두 RDL 파일은 같은 장치의 뱅크별 뷰이며 주소는 실제 바이트 오프셋을 사용한다. 두 파일을 합쳐 레지스터 14개, 필드 54개가 있다.
- `netlist.json`은 예제 프로젝트를 만들 때 사용한 Yosys 넷리스트다.

## 원본에서 다시 가져오기

1. **File → Import RTL Folder**에서 `rtl/`을 선택하고 `uart_top`을 연다. Yosys가 필요하다. 기존 넷리스트를 쓰려면 **Open Yosys Netlist**에서 `netlist.json`을 선택한다.
2. **Import SystemRDL**에서 위의 두 RDL 파일을 차례로 가져온다. Python 환경에 `systemrdl-compiler`가 필요하다.
3. **Save As Project**로 새 폴더에 저장한다. 수작업으로 작성한 리뷰 노트는 배포된 프로젝트를 **Open Project**로 열 때 확인할 수 있다.

RTL은 OpenCores UART16550 고정 커밋에서 가져왔으며 파일별 저작권 고지를 보존했다. [원본 RTL](https://github.com/freecores/uart16550/tree/2b0ad80d0968f201f95506854ad769c8a44abe2b/rtl/verilog) · [동봉한 라이선스](COPYING.LESSER)
