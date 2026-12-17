# BeyondRTL

기존 SiliconWorks 프로젝트는 **Open Project**로 그대로 열 수 있습니다. 새 프로젝트의 설계 파일은 `beyondrtl/project.json`에 저장합니다.

BeyondRTL은 RTL 설계 의도를 블록·포트·노트로 작성하고, 구현된 회로에서 신호 하나가 어디까지 영향을 주는지 추적하는 Windows 설계·리뷰 도구입니다.

[Windows 다운로드](https://github.com/jdkim93/BeyondRTL/releases/latest) · [요청 제어기 실습 결과](examples/request-controller) · [UART16550 예제](examples/uart16550) · [RTL 변경 비교 실습](examples/uart16550-rtl-changes) · [사용 가이드](docs/USER_GUIDE.md)

**v0.12.0** · [처음부터 따라 하는 실습](docs/WORKFLOWS.md) · [프로그램 구조와 데이터 흐름](docs/PROGRAM.md) · [RTL 분석 원리](docs/RTL_ENGINE.md) · [CLI 명령 모음](src/project_guides/beyondrtl-cli.instructions.md)

저장된 UART 예제는 실행 파일만으로 열 수 있습니다. 새 RTL을 분석하려면 [분석 도구](docs/RTL_ENGINE.md#windows에서-실행하기)를 설치하세요. 기존 예제는 세부 셀을 표시하며, 새로 분석한 RTL은 Logic Block 단위로 요약될 수 있습니다. 첫 재가져오기에서는 차이를 검토한 후 필요한 부분만 적용하세요.

GPU가 없거나 OpenGL 초기화에 실패하는 Windows 클라우드 PC에서는 **BeyondRTL-Windows-x64-Software.zip**을 선택하세요. Windows의 Direct3D 12 WARP로 CPU에서 화면을 그리며, 일반판과 같은 프로젝트를 열고 저장합니다.

| 도면 작성 | 설계 리뷰 | 구현 확인 |
| --- | --- | --- |
| [01 프로젝트](#step01) · [02 작업 화면](#step02) · [03 모듈 재사용](#step03) | [07 신호와 로직 그룹](#step07) · [08 계층 검색](#step08) · [09 설계 노트](#step09) | [12 영향 추적](#step12) · [13 변경 검토](#step13) |
| [04 로직 배치](#step04) · [05 포트](#step05) · [06 배선](#step06) | [10 RTL 가져오기](#step10) · [11 레지스터](#step11) | [14 요구사항](#step14) · [15 설계 진단](#step15) |

<a id="step01"></a>
## 01. 빈 프로젝트에서 시작하기

배포 ZIP을 풀고 **BeyondRTL.exe → File → New Project**에서 빈 폴더를 고릅니다. 이름을 `request-controller`로 지정하고 **Ctrl+S**로 저장합니다. 다시 열 때는 **File → Open Project**에서 같은 폴더를 선택합니다.

```text
request-controller/
├── .github/                    # 외부 편집기용 작업 지침
├── rtl/                        # Verilog 원본
├── rdl/                        # SystemRDL 원본
└── beyondrtl/
    ├── project.json            # 도면, 연결, 노트와 가져온 설계 정보
    └── defines.f               # RTL 매크로 및 헤더 검색 경로 (선택)
```

![빈 요청 제어기 프로젝트를 다시 연 Diagram](docs/screenshots/tutorial/start.png)

<a id="step02"></a>
## 02. 도면에서 보기와 편집 전환하기

아래는 배선을 마친 뒤의 전체 화면입니다. 왼쪽 트리에서 인스턴스를 찾고, 가운데 Diagram에서 배치하거나 연결하고, 오른쪽 Properties에서 선택 항목을 편집합니다. **휠**은 커서 위치를 기준으로 확대·축소하고 **가운데 버튼 드래그**는 도면을 이동합니다. **Fit**으로 전체 구성을 다시 봅니다. 툴바의 **1**은 선택 도구입니다.

![요청 제어기의 하이라키, 배치 툴바, 도면과 속성 패널](docs/screenshots/tutorial/overview.png)

<a id="step03"></a>
## 03. 모듈 하나를 정의하고 두 곳에 배치하기

**2 · Module**을 누르고 도면을 클릭합니다. Properties에서 정의명을 `request_if`, 인스턴스 이름을 `u_request`로 바꿉니다. **Properties → More → Reuse definition**으로 두 번째 인스턴스를 만들고 `u_request_aux`로 이름을 지정합니다. 이후 포트를 정의하면 두 인스턴스에 모두 나타납니다. 각 위치의 노트는 독립적으로 편집할 수 있습니다.

![u_request와 u_request_aux가 같은 request_if 정의를 사용하는 화면](docs/screenshots/tutorial/reuse.png)

<a id="step04"></a>
## 04. 조합 판단과 순차 저장 나누기

**4 · Combi**를 골라 요청을 판정하는 `u_arb`를 놓습니다. 오른쪽에 **5 · Sequential**로 판정 결과를 저장할 `u_hold`를 놓습니다. 하이라키의 종류 아이콘과 도면의 블록 헤더로 두 로직을 구별할 수 있습니다.

![두 모듈 옆에 배치한 조합 로직 u_arb와 순차 로직 u_hold](docs/screenshots/tutorial/logic.png)

<a id="step05"></a>
## 05. 포트를 만들고 폭 지정하기

**6 · Port**로 블록의 왼쪽 절반을 클릭하면 입력, 오른쪽 절반을 클릭하면 출력이 생깁니다. **Properties → Ports**에서도 추가할 수 있습니다. 아래 포트들을 준비합니다. `data`는 이름과 폭을 한 번 입력하면 재사용한 모듈에도 반영됩니다.

| 블록 | 입력 | 출력 |
| --- | --- | --- |
| u_request | | data (8), valid (1) |
| u_arb | data_in (8), valid_in (1) | grant (1) |
| u_hold | upper (4), next_grant (1) | |

![공통 모듈 정의의 data와 valid 출력 및 폭 편집 화면](docs/screenshots/tutorial/ports.png)

<a id="step06"></a>
## 06. 한 버스를 전체 폭과 일부 비트로 나누어 연결하기

**7 · Wire**로 `u_request.data`에서 `u_arb.data_in`으로 연결하고, 같은 출력에서 `u_hold.upper`로 한 번 더 연결합니다. 선을 선택한 뒤 **Properties → Receivers**에서 **upper 쪽 Source**를 열고 MSB **7**, LSB **4**를 적용합니다. 이제 첫 수신처는 `data[7:0]`, 둘째 수신처는 `data[7:4]`를 받습니다. 중간 4비트가 필요하면 같은 자리에서 **5**, **2**로 바꿉니다. 나머지는 `valid → valid_in`, `grant → next_grant`를 잇습니다.

![같은 data 출력에 연결된 두 수신처와 서로 다른 Source 범위](docs/screenshots/tutorial/wire.png)

<a id="step07"></a>
## 07. 신호 묶음과 기능 단위로 도면 정리하기

**8 · Signal Group**에서 `u_request`와 `u_arb`를 선택하고 그룹명을 `request_bus`로 지정합니다. **Include**로 기존 data와 valid를 편입합니다. 묶음을 선택하면 멤버를 확인할 수 있습니다.

![request_bus의 두 끝과 개별 신호 멤버](docs/screenshots/tutorial/bundle.png)

**Place → Group existing logic…**에서 `u_arb`와 `u_hold`를 선택해 `grant_control`로 묶습니다. **$grant_control**을 더블클릭하면 경계 안에서 원래 로직과 배선을 볼 수 있습니다. 처음부터 빈 기능 블록을 설계하려면 **3 · Logic Block**을 사용합니다.

![펼친 grant_control 경계 안의 조합·순차 로직과 내부 배선](docs/screenshots/tutorial/members.png)

<a id="step08"></a>
## 08. 이름만 아는 인스턴스 찾아 들어가기

여기서는 계층이 깊은 **UART16550** 예제를 엽니다. **Ctrl+P**에서 `i_uart_sync_flops`를 입력하면 결과에 인스턴스 경로가 나옵니다. 모듈 결과를 선택하면 부모 도면에서 해당 블록이 선택됩니다. **더블클릭**하면 내부로 들어갑니다. 현재 도면에서 위치만 찾을 때는 왼쪽 트리의 이름을 **한 번** 누릅니다.

![검색 결과에 나타난 UART 동기화 인스턴스 경로](docs/screenshots/tutorial/search.png)

![regs 아래의 동기화 모듈 내부로 들어간 도면](docs/screenshots/tutorial/inside.png)

<a id="step09"></a>
## 09. 설계 의도와 검증 조건을 회로에 연결하기

요청 제어기로 돌아와 `u_hold`를 선택합니다. 기능 노트 **F**에 ‘입력된 grant를 수신 측이 수락할 때까지 유지한다’를 쓰고, 검증 노트 **V**에는 ‘수락을 두 클록 동안 지연했을 때 grant가 유지되는지 확인한다’를 기록합니다. 편집 중 **F1**을 누르고 현재 도면의 포트를 선택하면 본문에 링크가 들어갑니다. 내부 도면 참조는 **F2**, 레지스터 참조는 **F3**으로 고릅니다. 키보드로는 `i` 입력 후 **Tab**으로 `inputs`를 완성하고 포트를 선택합니다.

![u_hold의 기능 노트와 next_grant 포트 참조](docs/screenshots/tutorial/note.png)

<a id="step10"></a>
## 10. RTL Top 파일을 가져와 내부 회로 리뷰하기

**File → Import RTL…**에서 `examples/uart16550/rtl/uart_top.v`를 선택하고 **Import**를 누릅니다. 기본 설정에서는 `SYNTHESIS`를 정의하지 않습니다. 필요한 경우 [전처리 설정](docs/USER_GUIDE.md#rtl-defines)을 확인하세요. 임시 리뷰에서 **regs → i_uart_sync_flops**로 들어가면 해당 모듈의 로직과 배선을 살펴볼 수 있습니다. 새 PC에서 RTL을 가져오려면 [Slang 및 Yosys 설치 안내](docs/RTL_ENGINE.md)를 확인하세요. 저장된 도면·노트부터 살펴보려면 **Open Project**에서 상위 폴더인 `examples/uart16550`을 엽니다.

저장된 `project.json`만 있으면 원본 RTL이나 분석 엔진 없이 Trace를 실행할 수 있습니다. 배선을 수정하면 현재 설계의 연결을 따라갑니다. 혼합 신호 모델의 지원 범위와 검토가 필요한 구문은 [RTL 분석 설계](docs/RTL_ENGINE.md)에서 확인하세요.

![UART RTL에서 가져온 동기화 모듈의 실제 내부 구조](docs/screenshots/tutorial/rtl.png)

<a id="step11"></a>
## 11. 레지스터 비트에서 설계 노트까지 이동하기

UART 프로젝트에서 **File → Import SystemRDL**로 `rdl/uart16550.rdl`을 선택합니다. **Registers**에서 `lcr` 행을 고른 뒤 하단의 `dlab` 필드를 누릅니다. 주소 **0x3**, 비트 **7**, SW 접근 **rw**, 리셋 **0**을 확인할 수 있습니다. 오른쪽 **Referenced by**에서 ‘분주기 프로그래밍’을 열면 이 비트를 참조한 설계 노트로 돌아갑니다. 새 원본을 가져오려면 Python과 systemrdl-compiler가 필요합니다.

![LCR 주소, DLAB 비트의 reset과 access, 해당 필드를 참조하는 노트](docs/screenshots/tutorial/register.png)

<a id="step12"></a>
## 12. 영향을 받는 범위와 두 포트 사이의 경로 추적하기

송신 FIFO에 쓰기가 전달되는 과정을 따라갑니다. **Trace**에서 From을 `uart_top/regs/transmitter.tf_push`로 설정하면 도달 가능한 포트를 확인할 수 있습니다.

![tf_push 하나를 시작점으로 지정한 조회](docs/screenshots/tutorial/from.png)

To에 `uart_top/regs/transmitter/fifo_tx/tfifo.we`를 지정하면 FIFO의 `push`를 지나 RAM 쓰기 허용 포트 `we`로 이어지는 경로가 남습니다. 포트의 짧은 선을 더블클릭하면 그쪽 이웃만 펼칩니다. 두 끝점을 이미 안다면 To부터 선택할 수 있습니다. **Export .txt**로 조회 결과를 저장합니다.

![tf_push에서 FIFO의 push를 거쳐 RAM의 we에 이르는 계층 경로](docs/screenshots/tutorial/path.png)

<a id="step13"></a>
## 13. 설계 변경을 비교하고 사람이 확인할 노트 찾기

**UART 예제 복사본**에서 진행합니다. 첫 사례는 RTL 쪽 `uart_top`에 1비트 입력 `review_enable`을 추가한 경우입니다. 수정한 Top 파일을 다시 가져와 자동으로 열린 **RTL Changes**에서 추가될 포트를 확인합니다. 해당 변경을 채택하려면 항목을 체크하고 **Apply RTL to project**를, 현재 설계를 유지하려면 **Keep project values**를 선택합니다.

**Ctrl+S**로 적용한 변경을 현재 프로젝트에 저장합니다. **Close**로 창을 닫은 뒤에도 상단 **RTL Changes**에서 다시 확인할 수 있습니다.

두 번째 사례에서는 RDL의 `lcr.dlab` 리셋값을 **0 → 1**로 바꾸고 다시 가져옵니다. 미리보기를 적용한 뒤 **Follow-ups**를 열면 이 필드를 참조해서 재검토가 필요한 노트가 모입니다. 원본 노트에서 설명을 확인하고 **Mark reviewed**로 완료합니다.

![DLAB 변경 후 검토가 필요한 UART 노트 목록](docs/screenshots/tutorial/follow.png)

<a id="step14"></a>
## 14. 요구사항에서 검증 근거 열기

요청 제어기에서 **9 · HSR**로 블록을 놓고 **Requirements**에 ‘수신 측이 수락할 때까지 grant를 유지한다’를 작성합니다. **Link module or port…**로 관련 포트를 연결하고, **Criteria**에는 ‘수락 대기 중 연속된 두 클록에서 grant가 같다’를 적습니다. 09장에서 작성한 **Check grant stability**를 첨부하면 기준에서 원본 검증 노트를 열 수 있습니다. 이 실습은 검증 계획을 기록한 단계이므로 **Satisfied**는 비워 둡니다.

![Grant stability 요구사항, 관련 포트, 판정 기준과 첨부 검증 노트](docs/screenshots/tutorial/hsr.png)

<a id="step15"></a>
## 15. GUI와 CLI로 같은 설계 진단하기

[CLI 사용 가이드](docs/USER_GUIDE.md#rtl-및-rdl-비교와-설계-탐색)에서 RTL·RDL 차이 비교, 노트 참조 검색, 비트 범위별 Trace 방법을 확인할 수 있습니다.

요청 제어기를 저장하고 **File → Validate Design…**을 실행합니다. 예제의 두 번째 인스턴스 `u_request_aux`는 포트를 공유하지만 배선을 추가하지 않았습니다. **Incomplete**에서 해당 포트를 확인합니다. PowerShell에서 같은 저장본에 대해 아래 명령을 실행하면 결과를 JSON으로 받을 수 있습니다. GUI는 편집 중인 설계까지 검사하므로 두 결과를 비교할 때는 먼저 저장합니다.

![요청 제어기의 미연결 포트를 보여주는 설계 진단](docs/screenshots/tutorial/diagnose.png)

```powershell
$sw = 'C:/tools/BeyondRTL.exe'
& $sw validate './examples/request-controller' | Out-String
& $sw inspect './examples/uart16550' 'uart_top/regs' | Out-String
& $sw connections './examples/uart16550' 'uart_top/regs/transmitter.tf_push' | Out-String
& $sw trace './examples/uart16550' 'uart_top/regs/transmitter.tf_push' 'uart_top/regs/transmitter/fifo_tx/tfifo.we' | Out-String
```

실습 저장본의 CLI 결과는 `valid: true`, 구조 오류 0건, 미연결 2건입니다. 두 항목 모두 `Request controller/u_request_aux`이며 메시지는 각각 `No wire for port data`, `No wire for port valid`입니다.

VS Code에서 프로젝트 루트를 열면 `.github/instructions/`에 설계 JSON·RTL·RDL용 지침이 있습니다. 외부 도구가 JSON을 수정할 때의 새로고침, 저장 충돌 처리와 CLI 종료 코드는 [사용 가이드](docs/USER_GUIDE.md)에 정리되어 있습니다.

Linux 지원은 사전 조사 단계입니다. [Linux 이식 조사 및 검증 계획](docs/LINUX_PORT.md)에 의존성, 수정할 코드와 테스트 순서를 정리했습니다.
