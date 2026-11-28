# AXI-Stream UART 검증 예제

Alex Forencich의 [verilog-uart 원본 커밋](https://github.com/alexforencich/verilog-uart/tree/1b867e53af738e4a8bc7c839ca2f1c07f40382dc)에서 가져온 세 Verilog 파일과 MIT 라이선스를 포함한다. 데이터 폭은 기본값 8이다. [라이선스](LICENSE)

## 도면 열기

**File → Open folder…**에서 `views/uart`, `views/uart_rx`, `views/uart_tx` 중 하나를 선택한다. 처음부터 분석하려면 **File → Import Verilog files…**에서 `rtl`의 세 파일을 함께 선택한다. `netlist.json`은 Yosys가 생성한 중간 결과다.

| 도면 | 표시 블록 | 표시 연결 | 수신 비트 연결 | 다중 비트 포함 FF 셀 |
|---|---:|---:|---:|---:|
| uart | 4 | 18 | 62 | 0 |
| uart_rx | 80 | 672 | 1,232 | 9 |
| uart_tx | 50 | 411 | 820 | 6 |

표시 블록에는 모듈의 입출력 경계와 필요한 상수 공급원이 포함된다. 한 신호가 두 곳에 도달하면 양쪽 수신처의 비트를 각각 센다. RX/TX의 내부 도면은 Yosys가 전개한 연산·MUX·레지스터 수준이다. 회귀 검사는 각 도면의 모든 선을 비트 단위로 다시 풀고, 원래 넷리스트의 수신처 및 그곳에 도달해야 하는 신호 ID와 대조한다. 최상위 모듈은 원본 `uart.v`의 이름으로 연결한 포트 18개를 별도로 대조한다.

**화면에서 확인할 연결.** 최상위 도면에서 입력 `prescale`을 따라가면 RX와 TX 양쪽에서 16비트가 수신된다. `s_axis_tdata` 8비트는 송신부의 입력으로, `m_axis_tdata` 8비트는 수신부에서 바깥 출력으로 연결된다. 두 `busy` 출력은 서로 다른 인스턴스에서 각각 `rx_busy`, `tx_busy`로 간다. [최상위 도면](uart.png) · [RX 전체 보기](uart_rx.png) · [TX 전체 보기](uart_tx.png)

## 재현

Git에는 미리 생성한 도면과 넷리스트를 포함한다. 공개 저장소의 해당 커밋에서 세 Verilog 파일을 받아 이 폴더의 `rtl/`에 두면 원본 가져오기 검사를 재현할 수 있다.

저장소 루트에서 다음 명령으로 동일한 전개 절차를 실행한다. 검증에 사용한 배포판은 `yowasp-yosys==0.71.0.0.post1285`이다.

```powershell
yowasp-yosys -Q -q -p 'read_verilog examples/uart/rtl/uart.v examples/uart/rtl/uart_rx.v examples/uart/rtl/uart_tx.v; hierarchy -check -top uart; proc; opt_clean; check -assert; write_json examples/uart/netlist.json'
cargo test --release --locked -- --include-ignored --nocapture
```

기본 테스트는 저장된 넷리스트를 사용한다. 위 명령은 설치한 Yosys로 세 원본 파일을 읽는 테스트도 실행한다. EXE의 `--export-rtl-view NETLIST MODULE OUTPUT_DIRECTORY`는 GUI와 같은 변환기로 새 프로젝트를 저장한다.

**지원 경계.** 이 예제의 직접 연결과 셀 종류를 검증했다. 파형·baud 타이밍·FSM의 행동은 이 검사 범위 밖이다. 최상위 도면에는 참조하는 하위 모듈의 정의도 포함된다. 양방향 포트, 0부터 시작하지 않거나 오름차순인 포트 범위, 명시적으로 비워 둔 셀 포트, 다중 구동, 미지원 셀에는 오류를 표시한다. Verilog 파일 모드는 선택한 소스를 임시 디렉터리에서 읽으므로 외부 include 경로·매크로·기술 라이브러리가 필요한 설계는 자체 빌드에서 만든 Yosys JSON을 사용한다.


최상위에서 `prescale` 선을 선택하고 Properties의 RX 또는 TX 수신 포트 아래 **Inside**를 누르면 해당 인스턴스의 내부 포트에서 추적을 이어간다. 분할된 버스는 표시된 포트 범위를 선택한다. **← Parent**는 이전 선택과 화면 위치를 복원한다. 하위 모듈 편집은 그 정의를 공유하는 인스턴스에 적용되며, 저장하면 최상위 프로젝트에 함께 기록된다.
