# SiliconWorks

Windows용 RTL 설계 편집기 첫 버전. [프로그램 설계 초안](docs/PROGRAM.md)에서 장기 기능과 데이터 모델을 설명한다.

## 시작

Windows x64에서는 [최신 릴리스](https://github.com/jdkim93/SiliconWorks/releases/latest)의 **Assets**에서 `SiliconWorks-Windows-x64.zip`을 내려받는다. 전체 압축을 풀고 `SiliconWorks.exe`를 실행한다. 실행과 예제 열기에는 Rust 설치가 필요 없다. **File → Open UART16550 example**로 전체 UART 도면을 열고, 빈 프로젝트는 **File → New project**로 시작한다.

1. 도면 상단의 플로팅 팔레트 또는 **Place** 메뉴에서 **Module**, **Combi**, **Sequential**을 고르고 캔버스를 클릭한다. 선택 도구에서 블록을 끌어 옮기고 마우스 가운데 버튼으로 화면을 이동한다.
2. **Port**를 고른 뒤 블록의 왼쪽 절반을 누르면 입력, 오른쪽 절반을 누르면 출력이 생긴다. 오른쪽 Properties의 **+ Input / + Output**도 같은 기능이다. 이름·폭·기능 노트를 여기서 편집한다.
3. 서로 다른 방향의 포트 점 두 개를 차례로 클릭하거나 점에서 점으로 드래그해 연결한다. 출력 하나는 여러 입력을 구동할 수 있다. Properties의 **Disconnect**로 선택한 연결을 끊는다.
4. **Reuse definition**으로 같은 정의의 인스턴스를 추가한다. 인스턴스 이름과 위치는 독립적이고, 포트와 기능 노트는 정의에 속한다.
5. **Save** 또는 **Ctrl+S**로 프로젝트 폴더를 선택한다. **Open**에서 같은 폴더를 선택하면 다시 열린다. 캔버스 빈 곳을 클릭한 뒤 **View → Properties panel**에서 프로젝트 이름을 바꿀 수 있다.

## 작업 환경

**View → Canvas theme**에서 밝은 Porcelain 또는 어두운 Midnight를 고른다. 선택은 Windows 사용자별로 저장되어 다음 실행에도 적용된다. **Drawing grid**와 **Use ruled grid**에서 격자의 표시 여부와 형태를 바꿀 수 있다.

## 신호 리뷰와 편집

- **선 선택** — Select에서 선을 클릭하면 같은 출력이 구동하는 모든 가지와 포트가 강조된다. Properties의 Driver 또는 Receivers에서 포트 이름을 누르면 해당 블록으로 이동한다. 선이 겹치는 지점을 다시 클릭하면 선택이 순환한다.
- **설계 그룹** — Group 도구로 두 블록을 차례로 누른 뒤 Properties에서 그룹명을 입력한다. 포트가 없는 상태로 저장할 수 있다. New member에서 신호 이름과 폭을 지정해 Add member를 누르면 방향에 맞는 포트와 연결이 생긴다. Reverse direction으로 반대 방향 멤버를 추가한다. 이미 연결한 선은 Include로 편입한다. Collapse members로 접거나 펼치고, Projects 패널의 Signal groups에서 다시 선택한다.
- **되돌리기** — Undo 또는 Ctrl+Z로 설계 편집을 되돌린다. Redo, Ctrl+Y 또는 Ctrl+Shift+Z로 다시 적용한다. 폭 변경과 연결 축소가 함께 복원된다. 이력은 열린 세션에서 최근 100개 편집을 보관한다.
- **화면 탐색** — 캔버스 위에서 휠로 커서 중심 확대·축소, 가운데 드래그로 이동한다. 트리의 인스턴스를 더블클릭하면 화면 중앙에 오고 Fit을 누르면 전체 도면을 볼 수 있다.

## 저장 범위

첫 버전은 폴더의 `project.json`에 정의·인스턴스·연결과 별도 layout 항목을 저장한다. 연결은 양쪽의 0번 비트부터 작은 쪽 폭만큼 대응한다. 폭 축소 시 기존 연결을 잘라 내며, 나중에 폭을 키워도 끊긴 상위 비트를 자동 복구하지 않는다. 가져온 RTL의 슬라이스는 원래 비트 범위를 붙인 포트 조각으로 표시한다. 캔버스에서 임의 범위를 지정하는 편집, 계층을 관통하는 추적, 저장형 리뷰 뷰와 장애물 회피 라우팅은 후속 단계다.

## Verilog 가져오기

**File → Import Verilog files…**에서 함께 분석할 소스 파일을 모두 선택하고, 목록에서 표시할 모듈을 고른다. Yosys가 RTL을 전개한 뒤 순차 프로세스를 셀로 변환한다. 각 모듈을 독립 도면으로 열어 검토하고 **Save**로 새 프로젝트 폴더에 저장할 수 있다. Yosys의 `write_json` 결과가 있으면 **Import RTL netlist…**로 직접 연다.

이 PC의 전용 Yosys 위치는 `%LOCALAPPDATA%/SiliconWorks/tools/yosys/Scripts/yowasp-yosys.exe`다. 다른 PC에서는 PATH의 `yosys` 또는 `yowasp-yosys`를 사용하거나, 환경 변수 `SILICONWORKS_YOSYS`를 실행 파일 경로로 지정한다. 저장된 프로젝트와 넷리스트를 열 때는 Yosys 설치가 필요 없다.

**File → Open UART16550 example**으로 전체 UART 컨트롤러를 연다. 왼쪽 트리에서 `regs → receiver → fifo_rx → rfifo`를 누르면 RAM 내부까지 내려간다. [전체 UART16550 예제](examples/uart16550/README.md) · [기존 AXI-Stream UART 예제](examples/uart/README.md)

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

속성 창에서 신호 색상·숨김, 블록 숨김, 그룹 접기를 변경한 뒤 **Save**로 저장한다. **View → Show all hidden items**로 원래 경로를 다시 볼 수 있다. 숨긴 모듈 내부에서 같은 폭의 입력과 출력 사이에 직접 연결이 확인되면 요약선을 표시한다. 이전 형식으로 저장한 도면도 열리며, 계층과 포트 대응 정보를 추가하려면 원본 RTL 또는 넷리스트를 다시 가져온다.

`src/router.rs`는 도면 좌표로 기존 경로와 블록의 충돌을 검사한다. 충돌 시 블록의 여백 경계를 기준으로 직교 격자를 만들고 거리·회전 비용으로 A* 탐색을 수행한다. 경로가 유지될 수 있으면 블록 이동 후에도 재사용한다. 포트가 겹쳐 탈출 경로가 없으면 도면 하단에 막힌 경로 수가 표시된다. 배선끼리의 교차와 공유 구간은 허용한다.


## Properties와 인스턴스 노트

블록을 선택하고 오른쪽 Properties 패널의 왼쪽 경계를 끌어 너비를 조절한다. 상단에서 현재 계층과 인스턴스·정의 이름을 확인한다. **Ports**에서는 방향과 이름·비트 폭·범위를 보고 편집한다. **Connections**에서 출발점 또는 도착점을 선택하면 해당 블록으로 이동하고 신호를 강조한다.

**Notes**에는 기능 노트와 검증 노트를 각각 여러 개 작성하고 개별 제목을 붙일 수 있다. `inputs.`, `outputs.` 또는 `modules.`을 입력하고 제안된 포트나 하위 인스턴스를 클릭한다. Tab 키로 첫 후보를 선택할 수도 있다. 노트 아래의 참조 링크를 클릭하면 도면에서 대상을 찾는다. 이름이 바뀌어도 참조는 같은 ID를 가리킨다.

첫 인스턴스에서 작성한 노트는 **More → Reuse definition**으로 처음 재사용할 때 새 인스턴스용 초안으로 복사된다. 이후에는 기능 설명과 검증 포인트를 인스턴스 경로별로 편집한다. 기존 프로젝트의 Function note는 열 때 각 인스턴스에 복사되며, **Save**하면 새 형식으로 저장된다.
