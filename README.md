# SiliconWorks

Windows용 RTL 설계 편집기 첫 버전. [프로그램 설계 초안](docs/PROGRAM.md)에서 장기 기능과 데이터 모델을 설명한다.

## 시작

Windows x64에서는 [최신 릴리스](https://github.com/jdkim93/SiliconWorks/releases/latest)의 **Assets**에서 `SiliconWorks-Windows-x64.zip`을 내려받는다. 전체 압축을 풀고 `SiliconWorks.exe`를 실행한다. 실행과 예제 열기에는 Rust 설치가 필요 없다. **File → Open Project**에서 `examples/uart16550/view`를 선택하면 전체 UART 도면이 열린다. 새 설계는 **File → New Project**에서 시작한다.

1. 도면 상단의 플로팅 팔레트 또는 **Place** 메뉴에서 **Module**, **Combi**, **Sequential**을 고르고 캔버스를 클릭한다. 선택 도구에서 블록을 끌어 옮기고 마우스 가운데 버튼으로 화면을 이동한다.
2. **Port**를 고른 뒤 블록의 왼쪽 절반을 누르면 입력, 오른쪽 절반을 누르면 출력이 생긴다. 오른쪽 Properties의 **+ Input / + Output**도 같은 기능이다. 이름·폭·기능 노트를 여기서 편집한다.
3. 서로 다른 방향의 포트 점 두 개를 차례로 클릭하거나 점에서 점으로 드래그해 연결한다. 출력 하나는 여러 입력을 구동할 수 있다. Properties의 **Disconnect**로 선택한 연결을 끊는다.
4. **Reuse definition**으로 같은 정의의 인스턴스를 추가한다. 인스턴스 이름과 위치는 독립적이고, 포트는 정의를 공유하고 노트는 각 인스턴스에서 편집한다.
5. **Save** 또는 **Ctrl+S**로 현재 프로젝트에 저장한다. **Open Project**에서 같은 폴더를 선택하면 다시 열린다. 캔버스 빈 곳을 클릭한 뒤 **View → Properties panel**에서 프로젝트 이름을 바꿀 수 있다.

## 작업 환경

**View → Canvas theme**에서 밝은 Porcelain 또는 어두운 Midnight를 고른다. 선택은 Windows 사용자별로 저장되어 다음 실행에도 적용된다. **Drawing grid**와 **Use ruled grid**에서 격자의 표시 여부와 형태를 바꿀 수 있다.

## 신호 리뷰와 편집

- **선 선택** — Select에서 선을 클릭하면 같은 출력이 구동하는 모든 가지와 포트가 강조된다. Properties의 Driver 또는 Receivers에서 포트 이름을 누르면 해당 블록으로 이동한다. 선이 겹치는 지점을 다시 클릭하면 선택이 순환한다.
- **설계 그룹** — Group 도구로 두 블록을 차례로 누른 뒤 Properties에서 그룹명을 입력한다. 포트가 없는 상태로 저장할 수 있다. New member에서 신호 이름과 폭을 지정해 Add member를 누르면 방향에 맞는 포트와 연결이 생긴다. Reverse direction으로 반대 방향 멤버를 추가한다. 이미 연결한 선은 Include로 편입한다. Collapse members로 접거나 펼치고, Projects 패널의 Signal groups에서 다시 선택한다.
- **되돌리기** — Undo 또는 Ctrl+Z로 설계 편집을 되돌린다. Redo, Ctrl+Y 또는 Ctrl+Shift+Z로 다시 적용한다. 폭 변경과 연결 축소가 함께 복원된다. 이력은 열린 세션에서 최근 100개 편집을 보관한다.
- **화면 탐색** — 캔버스 위에서 휠로 커서 중심 확대·축소, 블록이나 포트 위에서도 가운데 드래그로 선택을 유지한 채 화면을 이동한다. 하이라키에서 현재 열린 모듈은 밑줄, 도면에서 선택된 인스턴스는 황갈색 배경으로 표시한다. 하이라키의 삼각형을 클릭하면 가지를 펼치거나 접는다. 현재 도면의 인스턴스 이름을 한 번 누르면 해당 블록을 강조하고, 화면 밖에 있으면 배율을 유지하며 중앙으로 이동한다. 모듈 이름을 더블클릭하면 내부 도면이 열린다. 다른 계층의 블록은 이름을 우클릭한 뒤 **Find in parent drawing**을 선택하면 부모 도면에서 찾을 수 있다. **Fit**은 전체 도면을 화면에 맞춘다.

## 저장 범위

**New Project**에서 예를 들어 `fctrl` 폴더를 선택하면 `rtl/`, `rdl/`, `siliconworks/project.json`이 생긴다. RTL과 RDL 원본은 사용자가 관리한다. SiliconWorks는 JSON에 설계·도면·노트와 가져온 레지스터 정보를 저장한다. 폴더를 통째로 복사해 다른 컴퓨터에서 **Open Project**로 열 수 있다. 기존 평면 형식의 프로젝트도 원래 위치에서 열고 저장할 수 있다.

**Save As Project**는 선택한 폴더에 기본 폴더와 현재 JSON을 만든다. RTL·RDL 원본을 함께 전달하려면 해당 폴더를 복사한다. 이미 프로젝트가 있는 폴더를 선택하면 다른 위치를 선택하라는 메시지가 표시된다.

 연결은 양쪽의 0번 비트부터 작은 쪽 폭만큼 대응한다. 폭 축소 시 기존 연결을 잘라 내며, 나중에 폭을 키워도 끊긴 상위 비트를 자동 복구하지 않는다. 가져온 RTL의 슬라이스는 원래 비트 범위를 붙인 포트 조각으로 표시한다. 캔버스에서 임의 범위를 지정하는 편집, 계층을 관통하는 추적, 저장형 리뷰 뷰와 장애물 회피 라우팅은 후속 단계다.

## Verilog 가져오기

**File → Import RTL Folder**는 현재 프로젝트의 `rtl/`에서 폴더 선택 창을 연다. 외부 폴더도 선택할 수 있다. 하위 폴더의 Verilog와 SystemVerilog 소스를 함께 읽고 헤더를 포함 경로에 추가한다. 전개 후 표시할 모듈을 선택하면 임시 리뷰가 열린다. 이미 생성한 Yosys JSON은 **Open Yosys Netlist**에서 같은 리뷰로 열 수 있다.

리뷰 중 **Compare with original project**에서 모듈별 블록·포트·배선 차이를 확인한다. 추가할 블록과 배선은 **Apply**로 하나씩 원래 프로젝트에 반영한다. 새 블록에 연결된 배선은 블록을 먼저 추가한다. 기존 입력의 드라이버 변경, 삭제, 이름·폭 변경은 직접 확인하고 편집한다. **Return to original project**로 돌아가 **Save**해야 디스크에 반영된다. 리뷰 자체를 보관하려면 **Save As Project**를 사용한다.

이 PC의 전용 Yosys 위치는 `%LOCALAPPDATA%/SiliconWorks/tools/yosys/Scripts/yowasp-yosys.exe`다. 다른 PC에서는 PATH의 `yosys` 또는 `yowasp-yosys`를 사용하거나, 환경 변수 `SILICONWORKS_YOSYS`를 실행 파일 경로로 지정한다. 저장된 프로젝트와 넷리스트를 열 때는 Yosys 설치가 필요 없다.

**File → Open Project**에서 `examples/uart16550/view`를 선택해 전체 UART 컨트롤러를 연다. 왼쪽 트리에서 `regs → receiver → fifo_rx → rfifo`를 누르면 RAM 내부까지 내려간다. [전체 UART16550 예제](examples/uart16550/README.md) · [기존 AXI-Stream UART 예제](examples/uart/README.md)

## SystemRDL과 노트

**File → Import SystemRDL**에서 최상위 주소 맵을 정의하는 `.rdl` 파일을 선택한다. 기능 노트와 검증 노트에서 `regs.` 또는 `fields.`를 입력하고 Tab으로 가져온 항목을 선택한다. 예를 들어 `fields.fctrl.ctrl.enable` 링크를 누르면 주소, 비트 범위, SW 접근 속성이 표시된다. 같은 경로의 원본을 다시 가져오면 같은 종류·계층 이름의 참조가 유지된다. 삭제된 항목은 노트에서 **Missing from RDL**로 표시된다. **Save**하면 다른 컴퓨터에서도 원본이나 컴파일러 없이 저장한 정보를 사용할 수 있다.

RDL을 새로 가져올 컴퓨터에는 Python과 `systemrdl-compiler`가 필요하다. 예를 들어 PowerShell에서 다음처럼 설치한다.

```powershell
py -m venv "$env:LOCALAPPDATA/SiliconWorks/tools/rdl"
& "$env:LOCALAPPDATA/SiliconWorks/tools/rdl/Scripts/python.exe" -m pip install systemrdl-compiler
```

다른 Python 환경을 사용하면 `SILICONWORKS_RDL_PYTHON`을 해당 실행 파일 경로로 지정한다.

## 릴리스 버전 규칙

SiliconWorks는 앱 버전을 `MAJOR.MINOR.PATCH`로 표기한다. 호환성은 새 앱이 기존 프로젝트를 열어 설계·연결·노트를 보존하는지, 문서화된 CLI 명령이 계속 동작하는지를 기준으로 판단한다. 번호 체계는 [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html)을 따르며, 초기 개발 단계의 `0.x`에는 다음 프로젝트 규칙을 적용한다.

| 변경 내용 | 다음 버전 예시 |
| --- | --- |
| 기존 기능의 오류만 수정한다. 예를 들어 노트의 두 번째 신호 자동완성을 복구한다. | `0.2.0 → 0.2.1` |
| 사용자가 쓸 수 있는 기능을 추가한다. 예를 들어 기능 노트를 여러 개 작성하도록 한다. | `0.2.0 → 0.3.0` |
| 초기 개발 중 기존 프로젝트나 CLI와 호환되지 않는 변경을 도입한다. 릴리스 노트에 영향과 이전 방법을 명시한다. | `0.2.0 → 0.3.0` |

프로젝트 파일과 CLI의 호환성을 안정적으로 보장하기 시작하는 버전을 `1.0.0`으로 정한다. 이후에는 호환성을 깨는 변경에 MAJOR, 호환되는 기능 추가에 MINOR, 호환되는 오류 수정에 PATCH를 올린다. 여러 변경을 묶어 배포할 때는 가장 큰 변경을 기준으로 삼고, 올린 자리의 오른쪽 숫자는 0으로 돌린다. 문서만 수정하면 기존 앱 버전을 유지한다.

배포할 때는 `Cargo.toml`과 `Cargo.lock`의 `siliconworks` 버전을 맞추고, 해당 커밋에 같은 번호의 GitHub Release 태그(`vX.Y.Z`)를 붙인다. 이미 배포한 실행 파일을 수정해 다시 배포할 때도 새 번호를 사용한다.

## 소스에서 빌드

Windows용 Rust 1.89 이상과 해당 Rust 타깃에 맞는 Windows 링커가 필요하다.

```powershell
cargo test --release --locked
cargo run --release --locked
```

포트·정의·저장은 `src/model.rs`, 창과 캔버스는 `src/editor.rs`에 있다. RTL 가져오기는 `src/rtl.rs`에서 모듈 선택과 넷리스트 형식을 관리한다. `src/rtl/frontend.rs`는 외부 Yosys 실행, `blocks.rs`는 셀 분류와 포트 해석, `projection.rs`는 비트 연결·설계 모델·도면 배치를 담당한다.


포트를 선택하거나 끌면 포인터 반경 16포인트 안에서 방향과 폭이 맞는 가장 가까운 빈 입력 또는 대응 출력을 미리 표시한다. 신호를 선택하면 속성 창에서 수신처로 이동할 수 있다. **View → Grid pattern**에서 점, 선, 십자 격자를 선택한다. 화면 배선, 선택 거리와 격자는 `src/canvas.rs`, 드라이버와 수신처 조회는 `src/connection_index.rs`가 담당한다.


## 계층 리뷰와 배선

인스턴스 속성의 **Open instance**로 내부 도면을 열거나, 선을 선택하고 수신 포트의 **Inside**로 해당 포트를 따라간다. 조합 셀에서는 영향을 받을 수 있는 출력을 선택하고, 레지스터에서는 데이터·제어 입력의 역할을 확인한 뒤 **Cross sequential boundary**로 다음 단계에 들어간다. 일반 조합 연산의 출력은 보수적인 포트 단위 후보이며 조건별 시뮬레이션 결과와는 구별한다.

신호 색상은 고정된 128색 팔레트에서 고른다. 같은 실행 세션에서 최근 사용한 8색은 팔레트 상단에 표시된다. 속성 창에서 신호 색상·숨김, 블록 숨김, 그룹 접기를 변경한 뒤 **Save**로 저장한다. **View → Show all hidden items**로 원래 경로를 다시 볼 수 있다. 숨긴 모듈 내부에서 같은 폭의 입력과 출력 사이에 직접 연결이 확인되면 요약선을 표시한다. 이전 형식으로 저장한 도면도 열리며, 계층과 포트 대응 정보를 추가하려면 원본 RTL 또는 넷리스트를 다시 가져온다.

`src/router.rs`는 도면 좌표로 기존 경로와 블록의 충돌을 검사한다. 충돌 시 블록의 여백 경계를 기준으로 직교 격자를 만들고 거리·회전 비용으로 A* 탐색을 수행한다. 경로가 유지될 수 있으면 블록 이동 후에도 재사용한다. 포트가 겹쳐 탈출 경로가 없으면 도면 하단에 막힌 경로 수가 표시된다. 배선끼리의 교차와 공유 구간은 허용한다.


## Properties와 인스턴스 노트

블록을 선택하고 오른쪽 Properties 패널의 왼쪽 경계를 끌어 너비를 조절한다. 상단에서 현재 계층과 인스턴스·정의 이름을 확인한다. **Ports**에서는 방향과 이름·비트 폭·범위를 보고 편집한다. **Connections**에서 출발점 또는 도착점을 선택하면 해당 블록으로 이동하고 신호를 강조한다.

**Notes**에는 기능 노트와 검증 노트를 각각 여러 개 작성하고 개별 제목을 붙일 수 있다. 노트 탭 상단에는 `inputs.`, `outputs.`, `modules.`, `combi.`, `sequential.`, `regs.`, `fields.` 키워드가 표시된다. 키워드를 입력해 후보를 고르거나 **Pick from drawing**으로 현재 도면의 블록·포트·개별 신호선을 클릭하면 노트 커서 위치에 참조가 삽입된다. **Pick inside module**은 선택한 모듈의 내부 도면에서 대상을 고른다. Esc로 취소할 수 있다. 예를 들어 `i`를 입력하고 Tab을 누르면 `inputs.`가 완성된다. 포트 후보가 뜨면 ↑·↓로 고르고 Tab으로 실제 참조를 삽입한다. 포트나 블록이 없는 설계에서도 키워드까지는 완성할 수 있다. 노트 아래의 참조 링크를 클릭하면 도면에서 대상을 찾는다. 이름이 바뀌어도 참조는 같은 ID를 가리킨다.

블록 우측 상단의 파란 **F**와 보라 **V**는 각각 기능 노트와 검증 노트 목록을 연다. 기능 노트에서 아직 없는 이름(예: `sequential.rx_error_latch`)을 입력하고 **Create unimplemented reference** 후보를 클릭하면 F가 주황색과 점으로 표시된다. **Link in drawing** 또는 **Link inside module**로 실제 대상을 고르면 이 인스턴스의 기능 노트에서 같은 미구현 이름이 함께 연결된다. 검증 노트에는 언제든 자연어를 작성하고 실제 대상만 참조할 수 있다. 목록에서 노트 제목을 선택하면 해당 아이콘에서 현재 도면의 참조 블록·포트까지 희미한 점선 곡선이 나타난다. 같은 제목을 다시 누르면 곡선을 숨긴다.


첫 인스턴스에서 작성한 노트는 **More → Reuse definition**으로 처음 재사용할 때 새 인스턴스용 초안으로 복사된다. 이후에는 기능 설명과 검증 포인트를 인스턴스 경로별로 편집한다. 기존 프로젝트의 Function note는 열 때 각 인스턴스에 복사되며, **Save**하면 새 형식으로 저장된다.
