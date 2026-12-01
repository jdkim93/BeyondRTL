# SiliconWorks

SiliconWorks는 **RTL 설계 의도와 실제 신호 경로를 한 도면에서 리뷰하는 Windows 도구**입니다. RTL을 작성하기 전에는 블록·포트·기능 노트로 설계를 시작하고, 구현 후에는 Verilog와 SystemRDL을 가져와 내부 계층, 레지스터 필드, 검증 근거를 연결해 살펴볼 수 있습니다.

[Windows 다운로드](https://github.com/jdkim93/SiliconWorks/releases/latest) · [UART16550 예제](examples/uart16550/README.md) · [사용 가이드](docs/USER_GUIDE.md)

## RTL을 쓰기 전에 요청 제어기 설계하기

요청을 받는 `u_request`, 우선순위를 판단하는 조합 로직 `u_arb`, 선택 결과를 보관하는 순차 로직 `u_hold`를 배치한 장면입니다. 4비트 우선순위 입력을 선택하면 도면에서 해당 배선과 양 끝 포트가 강조됩니다. 각 블록의 **F**를 열어 중재 조건이나 grant 유지 조건을 기록할 수 있어, 아직 내부 구현이 정해지지 않은 시점에도 인터페이스를 리뷰할 수 있습니다.

![요청 제어기의 세 블록과 선택된 4비트 우선순위 배선](docs/screenshots/design.png)

## UART 수신 입력이 어느 FF를 거치는지 확인하기

UART16550 예제에서 `regs → i_uart_sync_flops`를 열면 동기화 모듈이 개별 플립플롭과 내부 배선으로 펼쳐집니다. 화면 오른쪽에는 선택한 첫 번째 샘플링 FF의 기능 노트가 열려 있습니다. 인스턴스 이름만 아는 경우에는 **Ctrl+P**로 검색해 부모 도면에서 해당 위치를 찾을 수 있습니다.

![UART 동기화 모듈의 내부 배선과 선택한 FF의 한국어 기능 노트](docs/screenshots/hierarchy.png)

## 포트 두 개 사이의 영향 경로 좁히기

중재기의 `u_arb.grant`가 레지스터의 `u_hold.next_grant`에 어떻게 이어지는지 **Trace**에서 확인한 장면입니다. **From**만 고르면 도달 가능한 포트를 탐색하고, **To**까지 지정하면 두 지점 사이의 경로를 강조합니다. 미완성 로직을 지나 보수적으로 포함된 경로는 주황색 점선으로 구분합니다.

![Trace의 From과 To, 경로 포트 목록 및 강조된 grant 경로](docs/screenshots/trace.png)

## 레지스터의 비트 정의에서 설계 노트로 이동하기

UART의 분주기 접근을 제어하는 **DLAB**가 어느 비트인지 확인하려면 **Registers**에서 `lcr`을 선택합니다. 비트 배치에서 `dlab`을 누르면 오른쪽에 주소 **0x3**, 비트 **[7:7]**, 소프트웨어 접근 권한 **rw**가 표시됩니다. 바로 아래 **Referenced by**의 ‘분주기 프로그래밍’을 누르면 이 필드를 사용하는 인스턴스의 기능 노트로 이동합니다.

![SystemRDL에서 가져온 UART LCR 레지스터와 선택한 DLAB 필드, 이를 참조하는 노트](docs/screenshots/registers.png)

## 요구사항을 회로와 검증 노트에 연결하기

“수신 측이 수락할 때까지 grant가 유지되어야 한다”는 요구사항을 **$HSR** 블록으로 작성한 예시입니다. 점선은 관련 포트를 가리키고, 오른쪽 **Criteria**에는 판정 기준과 ‘Check grant stability’ 검증 노트가 연결되어 있습니다. 이 장면은 검증 계획을 작성한 단계라 **Satisfied**가 비어 있습니다. 검토자는 원본 노트를 열어 확인한 뒤 결과를 기록할 수 있습니다.

![grant 안정성 HSR 블록의 포트 연결, 판정 기준, 검증 계획과 첨부 노트](docs/screenshots/hsr.png)

## 직접 열어보기

1. [최신 릴리스](https://github.com/jdkim93/SiliconWorks/releases/latest)에서 **SiliconWorks-Windows-x64.zip**을 받아 압축을 풀고 **SiliconWorks.exe**를 실행합니다.
2. **File → Open Project**에서 압축을 푼 폴더의 `examples/uart16550`을 선택합니다. 저장된 예제는 Rust, Yosys, SystemRDL 컴파일러 설치 없이 열 수 있습니다.
3. 왼쪽에서 **regs → i_uart_sync_flops**를 더블클릭해 내부 도면을 열거나, **Registers**에서 **lcr → dlab**을 선택해 위 장면을 따라갑니다.

새 프로젝트 만들기, RTL 변경 비교, 리뷰 작업함, CLI 조회 및 빌드 방법은 [사용 가이드](docs/USER_GUIDE.md)에 정리되어 있습니다.
