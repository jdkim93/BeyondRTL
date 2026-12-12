# SiliconWorks 사용 가이드

[사용 장면과 다운로드](../README.md) · [프로그램 설계 초안](PROGRAM.md)

## 시작

Windows x64에서는 [최신 릴리스](https://github.com/jdkim93/SiliconWorks/releases/latest)의 **Assets**에서 `SiliconWorks-Windows-x64.zip`을 내려받는다. 전체 압축을 풀고 `SiliconWorks.exe`를 실행한다. 실행과 예제 열기에는 Rust 설치가 필요 없다. **File → Open Project**에서 `examples/uart16550`를 선택하면 전체 UART 도면이 열린다. 새 설계는 **File → New Project**에서 시작한다.

1. 도면 상단의 플로팅 팔레트 또는 **Place** 메뉴에서 **Module**, **Combi**, **Sequential**을 고르고 캔버스를 클릭한다. 선택 도구에서 블록을 끌어 옮기고 마우스 가운데 버튼으로 화면을 이동한다.
2. **Port**를 고른 뒤 블록의 왼쪽 절반을 누르면 입력, 오른쪽 절반을 누르면 출력이 생긴다. 오른쪽 Properties의 **+ Input / + Output**도 같은 기능이다. 이름·폭·기능 노트를 여기서 편집한다.
3. 서로 다른 방향의 포트 점 두 개를 차례로 클릭하거나 점에서 점으로 드래그해 연결한다. 출력 하나는 여러 입력을 구동할 수 있다. Properties의 **Disconnect**로 선택한 연결을 끊는다.
4. **Reuse definition**으로 같은 정의의 인스턴스를 추가한다. 인스턴스 이름과 위치는 독립적이고, 포트는 정의를 공유하고 노트는 각 인스턴스에서 편집한다.
5. **Save** 또는 **Ctrl+S**로 현재 프로젝트에 저장한다. **Open Project**에서 같은 폴더를 선택하면 다시 열린다. 캔버스 빈 곳을 클릭한 뒤 **View → Properties panel**에서 프로젝트 이름을 바꿀 수 있다.

## HSR 요구사항과 검증 노트

도면에서 **9** 또는 **Place → HSR**을 선택하고 빈 곳을 클릭한다. 블록을 선택하면 Properties에서 제목과 Requirements를 편집할 수 있다. **+ Criterion**으로 판정 기준을 추가하고, 각 기준에 확인 내용과 Verification note를 첨부한다. **Satisfied**는 사용자가 직접 체크한다. 첨부한 노트를 클릭하면 원본 노트가 열린다. 원본을 삭제하면 기존 링크에 누락 표시가 남는다.

**Link module or port…**로 현재 도면의 모듈이나 포트를 연결하면 점선으로 관계가 표시된다. 관련 포트 옆 **From / To**로 Trace를 연다. **Ctrl+P**에서 HSR 제목, 요구사항, 판정 기준과 확인 내용을 검색할 수 있다.

## 설계 전체 검색

상단 돋보기 또는 **Ctrl+P**로 인스턴스·모듈 정의명, 로직, 포트·신호, 와이어 그룹, 레지스터·필드, 기능·검증 노트의 제목과 본문을 검색한다. 결과에는 인스턴스 경로가 함께 표시된다. 위·아래 키로 고른 뒤 Enter를 누르거나 결과를 클릭하면 해당 위치로 이동한다. Esc로 닫으면 원래 화면을 유지한다. 모듈 결과는 부모 도면에서 블록을 선택하고, 노트 결과는 Properties에서 해당 노트를 연다. 포트나 레지스터·필드를 우클릭하고 **Find referencing notes**를 선택하면 그 항목을 직접 참조한 노트만 조회한다.

## Copilot 및 읽기 전용 CLI

프로젝트 루트를 VS Code에서 열면 `.github/copilot-instructions.md`가 설계 탐색의 시작점이 된다. `.github/instructions/`에는 설계 JSON, RTL, SystemRDL용 경로별 지침이 있다. 새 프로젝트 생성·Save As·기존 프로젝트 열기에서 누락된 파일만 추가한다. 사용자 RTL 규칙은 `rtl.instructions.md`에 작성한다.

PowerShell에서 아래의 실행 파일 경로를 실제 위치로 바꾼다. 인자에는 프로젝트 폴더를 지정하고, 출력의 경로 또는 ID 키를 다음 조회에 사용한다. 모든 조회는 디스크에 저장된 설계에서 실행된다.

```powershell
$sw = 'C:/tools/SiliconWorks.exe'
& $sw validate . | Out-String
& $sw validate './draft.json' | Out-String
& $sw inspect . | Out-String
& $sw inspect . 'uart_top/regs' | Out-String
& $sw connections . 'uart_top/$inputs.wb_clk_i' | Out-String
& $sw trace . 'FROM_PORT' 'TO_PORT' | Out-String
```

**File → Validate Design…**은 저장 전 편집을 포함해 설계를 검사한다. CLI의 `validate`는 프로젝트 폴더 또는 임의의 설계 JSON 파일을 읽고, 오류를 `errors`, 미연결 포트나 빈 Logic Block을 `incomplete`에 기록한다. 구조 오류나 읽기 실패는 종료 코드 1, 정상 설계와 미완성 항목만 있는 설계는 0을 반환한다.

외부 파일은 약 1초 간격으로 확인한다. 연속 두 번 같은 내용이 관측되고 유효한 설계 변경이 있으면 로컬 편집이 없을 때 자동 반영한다. 공백·들여쓰기만 바뀌면 도면을 유지한다. JSON 작성이 끝나지 않았거나 검증에 실패하면 마지막 정상 도면을 유지한다. 양쪽에 변경이 있으면 **Save local copy…**로 로컬 작업을 다른 프로젝트에 보관하거나 **Reload disk version**으로 외부 버전을 채택한다. 일반 저장은 처음 읽은 디스크 버전과 일치할 때만 진행한다.

## Trace와 가상 로직 블록

도면에서 포트를 우클릭해 **Trace from this port** 또는 **Trace to this port**를 선택한다. Trace 탭에서 전체 인스턴스 경로와 포트 이름으로 검색할 수도 있다. From만 지정하면 도달 가능한 포트 목록이 나타난다. To부터 지정하면 From을 고를 때까지 기다린다. 두 포트를 지정하면 둘 사이의 경로가 표시된다. **Export .txt**로 현재 조회의 전체 포트와 경로를 저장한다.

계층 박스에서 블록 본체를 한 번 클릭하면 모든 포트의 이웃이 펼쳐진다. 포트에 붙은 짧은 선을 더블클릭하면 해당 쪽만 펼쳐진다. 안쪽 선은 내부 로직, 바깥쪽 선은 외부 연결을 보여준다. 청록색은 추적 경로, 회색은 추가로 펼친 이웃, 주황색 점선은 내부 미완성으로 포함한 출력이다. 입력에서 출발한 가지 하나라도 내부에서 끊기면 그 입력이 해당 블록의 모든 출력에 영향을 줄 수 있다고 본다.

`3`을 누르고 도면을 클릭하면 그 자리에 빈 Logic Block이 생긴다. **Place → Group existing logic…**에서는 같은 도면의 Combi·Sequential 로직을 골라 묶는다. 외부로 이어지는 기존 배선에는 경계 포트가 생긴다. 처음부터 설계할 때는 Properties에서 포트와 노트를 작성하고, **Edit members**로 내부 로직을 지정한 뒤 **Internal port bindings**에서 각 경계 포트와 내부 포트를 연결한다. 하이라키뷰와 도면에는 그룹 이름 앞에 `$`가 표시된다. Properties에서는 이름만 입력한다. 그룹을 더블클릭하면 같은 도면에서 경계 안에 멤버와 배선이 펼쳐진다. 하이라키뷰의 Logic 및 FF 필터로 멤버 표시를 조절한다.

## 작업 환경

도면에서는 툴바 순서대로 `1` 선택, `2` 모듈, `3` Logic Block, `4` 조합 로직, `5` 순차 로직, `6` 포트, `7` 와이어, `8` Signal Group, `9` HSR을 사용한다. 신호선을 선택하고 `C`를 누르면 최근 사용 색상이 포함된 팔레트가 열린다.

일반 탐색에서 `F2`는 선택한 모듈 내부, `F3`은 레지스터 뷰를 연다. `F1`은 레지스터 뷰에서는 현재 도면으로 돌아가고, 도면에서는 상위 모듈로 한 단계 올라간다.

노트를 선택하거나 편집하는 동안 `F1`은 현재 도면, `F2`는 해당 모듈의 내부 도면, `F3`은 레지스터 뷰에서 참조를 고른다. 고른 참조는 본문의 커서 위치에 들어가며, 선택한 텍스트가 있으면 그 범위를 대체한다. `Esc`로 선택을 취소하고 본문으로 돌아간다.

**View → Canvas theme**에서 밝은 Porcelain 또는 어두운 Midnight를 고른다. 선택은 Windows 사용자별로 저장되어 다음 실행에도 적용된다. **Drawing grid**와 **Use ruled grid**에서 격자의 표시 여부와 형태를 바꿀 수 있다.

## 신호 리뷰와 편집

- **선 선택** — Select에서 선을 클릭하면 같은 출력이 구동하는 모든 가지와 포트가 강조된다. Properties의 Driver 또는 Receivers에서 포트 이름을 누르면 해당 블록으로 이동한다. 선이 겹치는 지점을 다시 클릭하면 선택이 순환한다.
- **설계 그룹** — Group 도구로 두 블록을 차례로 누른 뒤 Properties에서 그룹명을 입력한다. 포트가 없는 상태로 저장할 수 있다. New member에서 신호 이름과 폭을 지정해 Add member를 누르면 방향에 맞는 포트와 연결이 생긴다. Reverse direction으로 반대 방향 멤버를 추가한다. 이미 연결한 선은 Include로 편입한다. Collapse members로 접거나 펼치고, Projects 패널의 Signal groups에서 다시 선택한다.
- **되돌리기** — Undo 또는 Ctrl+Z로 설계 편집을 되돌린다. Redo, Ctrl+Y 또는 Ctrl+Shift+Z로 다시 적용한다. 폭 변경과 연결 축소가 함께 복원된다. 이력은 열린 세션에서 최근 100개 편집을 보관한다.
- **화면 탐색** — 캔버스 위에서 휠로 커서 중심 확대·축소, 블록이나 포트 위에서도 가운데 드래그로 선택을 유지한 채 화면을 이동한다. 하이라키에서 현재 열린 모듈은 밑줄, 도면에서 선택된 인스턴스는 황갈색 배경으로 표시한다. 하이라키의 삼각형을 클릭하면 가지를 펼치거나 접는다. 현재 도면의 인스턴스 이름을 한 번 누르면 해당 블록을 강조하고, 화면 밖에 있으면 배율을 유지하며 중앙으로 이동한다. 모듈 이름을 더블클릭하면 내부 도면이 열린다. 다른 계층의 블록은 이름을 우클릭한 뒤 **Find in parent drawing**을 선택하면 부모 도면에서 찾을 수 있다. **Fit**은 전체 도면을 화면에 맞춘다.

## 저장 범위

**New Project**에서 예를 들어 `fctrl` 폴더를 선택하면 `rtl/`, `rdl/`, `siliconworks/project.json`이 생긴다. RTL과 RDL 원본은 사용자가 관리한다. SiliconWorks는 JSON에 설계·도면·노트와 가져온 레지스터 정보를 저장한다. 폴더를 통째로 복사해 다른 컴퓨터에서 **Open Project**로 열 수 있다. 기존 평면 형식의 프로젝트도 원래 위치에서 열고 저장할 수 있다.

**Save As Project**는 선택한 폴더에 기본 폴더와 현재 JSON을 만든다. RTL·RDL 원본을 함께 전달하려면 해당 폴더를 복사한다. 이미 프로젝트가 있는 폴더를 선택하면 다른 위치를 선택하라는 메시지가 표시된다.

**File → Export Review Copy…**에서 별도 폴더를 선택하면 공유용 `project.json` 하나를 만든다. 이 기능을 지원하는 SiliconWorks에서 **Open Project**로 그 폴더를 열 수 있다. 감사본에는 모듈 계층과 인터페이스, 검증 노트, HSR과 첨부 관계가 남는다. 내부 블록은 검증 노트의 소유자이거나 검증 노트·HSR이 참조한 경우에 포함하고, 내부 포트는 참조된 것만 포함한다. 검증 노트 본문과 HSR의 요구사항·근거는 입력한 그대로 공유된다. 참조된 RDL 필드는 상위 레지스터와 함께 남는다.

감사본의 **Trace**에서 시작 포트와 도착 포트를 선택하면 공개 지점 사이의 영향 관계를 볼 수 있다. 중간 셀과 배선을 거치는 경로도 하나의 영향 관계로 표시되며, 비트 범위와 불확실한 경로가 유지된다. 기능 노트·초안, 내부 배선, RTL 리뷰 이력과 원본 파일 경로는 내보내기에서 제외한다. 삭제된 검증 대상에 대한 참조가 있으면 내보내기 결과에 오류가 표시된다.

배선을 처음 연결하면 양쪽의 0번 비트부터 작은 쪽 폭만큼 대응한다. 선을 선택하고 **Properties → Receivers**에서 원하는 수신처 아래의 **Source [MSB:LSB]**를 연다. MSB와 LSB를 지정하고 **Apply**를 누르면 선택한 출력 범위가 해당 입력의 0번 비트부터 연결된다. 예를 들어 8비트 출력을 A에는 그대로 두고, 4비트 입력 B에는 MSB 7·LSB 4, C에는 MSB 5·LSB 2를 지정할 수 있다. 폭 축소 시 기존 연결을 잘라 내며, 나중에 폭을 키워도 끊긴 상위 비트를 자동 복구하지 않는다. 가져온 RTL의 슬라이스는 원래 비트 범위를 붙인 포트 조각으로 표시한다. 계층을 넘는 경로는 Trace 탭에서 확인한다.

## Verilog 가져오기

**File → Import RTL…**에서 Top을 선언한 `.v` 또는 `.sv` 파일을 선택한다. 파일에 활성 모듈이 여러 개면 그중 하나를 고른다. 선택한 파일의 폴더와 하위 폴더에서 전개에 필요한 모듈을 찾으며, 모듈명과 파일명은 달라도 된다. 공통 헤더의 `include`와 `define`은 Slang 전처리기가 처리한다. 의존성 후보가 모호하면 오류에 표시된 경로를 확인한다. 가져오기에 성공하면 임시 리뷰가 열린다. 이미 생성한 Yosys JSON은 **Open Yosys Netlist**에서 같은 리뷰로 열 수 있다.

**Compare with original project**를 열면 현재 설계와 처음 가져온 RTL 구조를 비교한다. 항목을 선택하고 **Preview RTL changes**에서 추가·삭제·폭 축소·배선 교체의 영향과 관련 노트를 확인한 후 **Apply**한다. 새 블록과 그 배선은 함께 선택할 수 있다. **Keep project**는 현재 설계를 유지한 결정을 기록한다. **Decide later**는 검토 기준을 변경하지 않는다. 이름만으로 대응이 모호한 항목은 직접 확인한다.

검토 기준은 프로젝트 JSON의 `rtlReview`에 원본 경로·선택한 모듈별로 저장된다. **Record matching items**는 일치하는 항목의 기준만 기록한다. 반영·유지 결정 때도 일치 항목의 기준이 함께 갱신된다. 이미 유지하기로 한 차이는 **Include reviewed**로 다시 볼 수 있다. 프로젝트나 RTL 값이 달라지면 다시 검토 대상으로 나타난다. 비교 창의 Undo/Redo는 원래 프로젝트의 결정을 되돌리거나 재적용한다. **Return to original project → Save**로 디스크에 기록한다.

**Follow-ups** 버튼은 변경으로 확인이 필요한 노트 수를 표시한다. 같은 노트에서 여러 참조가 바뀌어도 한 건으로 묶인다. 내용을 검토하면 **Mark reviewed**, 대상이 사라졌다면 **Open note → Replace reference** 또는 **Unlink**를 사용한다. Unlink는 표시 이름을 일반 텍스트로 남긴다. 작업이 남아 있어도 저장할 수 있다.

새 PC에서는 Python 3.12 x64를 설치한 뒤 PowerShell에서 프로젝트 루트의 `./scripts/install-rtl.ps1`을 한 번 실행한다. Slang과 Yosys를 사용자 전용 환경에 설치한다. 저장된 프로젝트 열기와 Trace에는 외부 도구가 필요 없다. [설치 옵션 및 지원 범위](RTL_ENGINE.md)를 참고한다.

**File → Open Project**에서 `examples/uart16550`를 선택해 전체 UART 컨트롤러를 연다. 왼쪽 트리에서 `regs → receiver → fifo_rx → rfifo`를 누르면 RAM 내부까지 내려간다. [전체 UART16550 예제](../examples/uart16550/README.md)

## SystemRDL과 노트

**File → Import SystemRDL**에서 최상위 주소 맵을 정의하는 `.rdl` 파일을 선택한다. 가져오기 미리보기에서 해당 맵의 변경 전후 값과 영향을 받는 노트를 확인하고 **Apply**하면 맵과 작업함이 함께 갱신된다. 취소하면 기존 상태가 유지된다. 기능 노트와 검증 노트에서 `regs.` 또는 `fields.`를 입력하고 Tab으로 가져온 항목을 선택한다. 예를 들어 `fields.fctrl.ctrl.enable` 링크를 누르면 주소, 비트 범위, SW 접근 속성이 표시된다. 같은 경로의 원본을 다시 가져오면 같은 종류·계층 이름의 참조가 유지된다. 삭제된 항목은 노트에서 **Missing from RDL**로 표시된다. **Save**하면 다른 컴퓨터에서도 원본이나 컴파일러 없이 저장한 정보를 사용할 수 있다.

**Registers** 탭에서 맵을 고르고 이름·필드명·16진 주소로 검색한다. 같은 주소에 배치한 읽기·쓰기 레지스터와 반복 그룹의 인스턴스는 각각 선택한다. 목록의 Reset은 필드 초기값을 합친 값이다. SW는 필드 권한이 같으면 RO·WO·RW 등으로, 다르면 Mixed로 표시한다.

레지스터를 누르면 아래에 32비트 단위의 필드 배치가 열린다. 필드 아래의 Reset과 Access를 보고, 넓은 레지스터는 Word 버튼으로 이동한다. Access에는 기본 권한 아래에 W1C, W0C, RC 등 선언된 동작이 표시된다. 우측 Properties는 레지스터 이름·설명·비고를 유지하며, 필드를 누르면 아래에 필드 제목·설명·접근 동작을 추가한다. Referenced by는 현재 선택한 항목을 참조하는 노트를 연다. 기존 프로젝트는 저장된 정보로 열리며 같은 RDL을 다시 가져와 적용하면 새 속성이 채워진다.

Golden 문서 생성용 RDL의 절·표 묶기, 주소 공백, 접근 효과와 내부 전용 마스크는 [RDL 작성 규칙](../.github/instructions/rdl-golden.instructions.md)에 정리되어 있다. SiliconWorks 프로젝트를 열거나 생성하면 이 지침이 프로젝트의 .github/instructions/에도 추가된다.

노트 안의 레지스터·필드 참조를 누르면 해당 맵과 비트로 이동한다. **← Diagram**으로 읽던 도면으로 돌아가고, **Referenced by**에서 다른 노트를 선택하면 그 인스턴스와 노트가 열린다. 노트 편집 중 **Pick from registers**로 들어가면 선택한 필드가 커서 위치에 삽입된다. 레지스터 전체를 삽입하려면 행을 선택하고 **Insert in note**를 누른다.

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

일반판은 OpenGL을 사용한다. GPU 없는 Windows 클라우드 PC에서는 릴리스의 **SiliconWorks-Windows-x64-Software.zip**을 풀어 `SiliconWorks.exe`를 실행한다. 이 버전은 Windows의 Direct3D 12 WARP 소프트웨어 어댑터가 필요하다. 두 버전은 같은 편집기와 프로젝트 형식을 사용한다.

두 배포 ZIP을 함께 만들려면 Windows에서 `./scripts/package-windows.ps1`을 실행한다. 결과는 `dist/`에 저장된다. 소프트웨어판만 개발용으로 실행하려면 `cargo run --locked --no-default-features --features software`를 사용한다.

Windows용 Rust 1.89 이상과 해당 Rust 타깃에 맞는 Windows 링커가 필요하다.

```powershell
cargo test --release --locked
cargo run --release --locked
```

포트·정의·저장은 `src/model.rs`, 창과 캔버스는 `src/editor.rs`에 있다. RTL 가져오기는 `src/rtl.rs`에서 모듈 선택과 넷리스트 형식을 관리한다. `src/rtl/frontend.rs`는 입력 선택, `slang.rs`와 `yosys.rs`는 분석기 연동, `blocks.rs`는 셀 분류와 포트 해석, `projection.rs`는 비트 연결·설계 모델·도면 배치를 담당한다.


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
