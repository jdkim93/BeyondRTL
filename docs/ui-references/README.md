# RTL 편집기 UI 레퍼런스

## 블록 형태와 색상

![동일한 4비트 신호를 세 팔레트로 표시한 시안](block-palette-study.png)

세 줄 모두 같은 회로와 선택 상태를 사용한다. A는 중립적인 밝은 도면, B는 기존 Altium 참고 화면에 가까운 종이색 도면, C는 어두운 도면이다. 첫 구현 후보는 A다. 캔버스 `#F5F6F3`, 블록 본문 `#FFFFFF`, 글자 `#243344`, 일반 배선 `#516479`, 추적 강조 `#AE500D`를 쓴다.

헤더의 종류 아이콘과 짧은 라벨은 블록을 분류하고, 바로 아래 인스턴스명은 현재 추적하는 대상을 식별한다. 본문은 포트 전용으로 남긴다. 입력 핀은 빈 원, 출력 핀은 채운 원으로 표시한다. 화면을 축소했을 때도 블록 종류색과 리뷰어가 지정한 신호색이 겹치지 않도록 종류색은 헤더로 한정한다. 이 이미지는 정적 디자인 시안이다.

참고한 구성은 [React Flow Base Node](https://reactflow.dev/ui/components/base-node), [Database Schema Node](https://reactflow.dev/ui/components/database-schema-node), [IBM Carbon 색상 레이어](https://www.carbondesignsystem.com/building-blocks/foundations/color/guidelines)다. 팔레트와 RTL 기호 조합은 SiliconWorks용 제안이다.

## Figma와 React Flow에서 가져올 편집 방식

다음 비교의 기준 화면은 [현재 SiliconWorks 캔버스](../../dist/workspace-preview.png)다. 적용안은 다음 UI 시안에서 시험할 설계 가설이다.

| 대상 | 공식 자료에서 관찰한 점 | SiliconWorks 적용안 |
|---|---|---|
| Figma 패널·도구 | 탐색, 배치 도구, 선택 대상의 속성을 서로 다른 위치에서 제공한다. UI3 개발팀은 자동으로 나타났다 사라지는 패널을 시험한 뒤 화면 안정성을 중요한 기준으로 삼았다. | 상단 배치 팔레트와 왼쪽 트리는 고정한다. 오른쪽 Properties에 고정/접기 선택을 두고, 선택이 바뀌면 내용만 전환한다. 패널을 펼쳐도 추적 중인 포트가 가려지지 않는지 시험한다. |
| 선 | React Flow는 직선·베지어·직각·둥근 직각을 제공한다. 보이는 선과 클릭 영역의 폭을 따로 지정할 수 있다. | 긴 수평·수직 구간은 유지하고 꺾이는 곳에만 작은 반경을 적용한다. 기존의 넓은 선 선택 영역을 유지한다. 교차점은 비워 두고 실제 분기에만 접속점을 그린다. |
| 격자 | 점·선·십자 패턴을 선택하거나 다른 간격으로 겹칠 수 있다. | 배선과 격자가 모두 가로·세로인 현재 도면에서는 옅은 점을 기본 후보로 삼는다. 축소하면 잔점을 먼저 없애고 인쇄 도면형 줄 격자는 선택지로 둔다. |
| 포트 | 핸들별 위치와 식별자를 지정하고 연결 중인 대상과 유효한 대상을 구분해 꾸밀 수 있다. | 출력을 끌 때 연결 가능한 입력에만 링을 표시한다. 이미 구동 중인 입력은 이유를 표시하고, 연결 가능 여부는 실제 모델의 규칙과 일치시킨다. 폭이 다른 두 포트를 허용할 때는 연결될 비트 범위를 미리 표시한다. |
| 블록 | 커스텀 노드는 본문과 핸들 배치를 독립적으로 구성할 수 있다. | 인스턴스 이름을 가장 눈에 띄게 두고 종류는 작은 아이콘으로 구분한다. 입력과 출력을 각 열의 첫 행부터 배치하고 버스 폭은 해당 포트명 곁에 쓴다. 축소 시 포트 글자를 먼저 감추고 선택 중인 끝점은 남긴다. |

검토 장면은 현재 예제의 `priority_o`와 `accepted_o`다. 전자는 4비트 순방향 신호, 후자는 반대 방향으로 돌아오는 신호다. 같은 축척에서 두 경로의 방향과 폭을 읽고, 연결 드래그 중 유효한 수신처를 식별할 수 있는지 비교한다.

공식 자료 — [Figma 패널과 탐색](https://help.figma.com/hc/en-us/articles/360039831974-Explore-the-navigation-bar-and-left-sidebar) · [Figma UI3 설계 과정](https://www.figma.com/blog/behind-our-redesign-ui3/) · [React Flow 선 비교](https://reactflow.dev/examples/edges/edge-types) · [선 선택 영역](https://reactflow.dev/api-reference/types/default-edge-options) · [격자](https://reactflow.dev/api-reference/components/background) · [포트](https://reactflow.dev/learn/customization/handles) · [커스텀 노드](https://reactflow.dev/examples/nodes/custom-node)

공식 제품 문서에서 수집한 화면 7장과 SiliconWorks에 적용할 인터랙션 제안이다. 원본 이미지는 각 제조사의 제품 화면이다. 아래 이미지는 로컬 파일이므로 오프라인에서도 열린다.

## Rider — 시각적 기준

| 밝은 테마 | 어두운 테마 |
|---|---|
| ![Rider 밝은 작업 공간](rider-light.png) | ![Rider 어두운 작업 공간](rider-dark.png) |

두 테마에서 탐색 트리, 편집 영역, 창 가장자리의 도구가 어떻게 구분되는지 비교한다. 우리 화면에서는 중립적인 캔버스와 얇은 구획선을 쓰고, 채도가 높은 색은 선택한 신호와 사용자가 지정한 리뷰 그룹에 우선 배정하는 안을 권한다. 테마가 달라져도 포트 방향, 실선·점선, 분기점 모양은 동일하게 읽혀야 한다. [JetBrains Rider New UI](https://www.jetbrains.com/help/rider/New_UI.html)

## Altium Designer — 회로도 탐색과 선택

![Altium 회로도 작업 공간](altium-workspace.webp)

**작업 공간.** 왼쪽 프로젝트 트리에서 문서를 찾고 중앙 회로도에서 작업하는 화면이다. SiliconWorks에서는 트리에 모듈 인스턴스를 표시하고, 상단에는 현재 인스턴스 경로를 둔다. 계층이 깊어져도 어느 FIFO를 보고 있는지 구별할 수 있어야 한다. [Altium 설계 환경](https://www.altium.com/documentation/altium-designer/design-environment)

| 연결 탐색기와 설계 화면 | 시트에서 대상을 선택한 결과 |
|---|---|
| ![연결 탐색기와 회로도](altium-connectivity.webp) | ![선택한 대상과 다른 시트의 대응 위치](altium-selection.webp) |

**연결 추적.** 왼쪽 목록에서 고른 항목을 캔버스에서도 식별할 수 있다. 이 동작을 양방향으로 적용한다. 선을 누르면 속성 패널에 구동 포트·수신 포트·비트 범위를 표시하고, 목록에서 수신점을 누르면 해당 인스턴스를 캔버스에서 강조한다. 여러 창을 한꺼번에 펼치는 정도는 실제 작업 밀도를 보고 결정한다. [Altium Navigator](https://www.altium.com/documentation/altium-designer/sch-pcb/navigator-panel)

## CLion — 보조 패널과 캔버스 면적

![CLion 도구 창 구성](clion-workspace.png)

![접힌 도구 창 바](clion-tool-window-bar.png)

도구 창을 펼쳤을 때와 탭만 남겼을 때의 면적 차이를 본다. 이 자료는 패널 동작을 비교하는 용도다. 우리 화면에서는 추적을 시작할 때 하단 결과 패널을 열고, 닫으면 캔버스의 줌과 선택을 유지한다. 첫 화면에 빈 결과 표를 상시 배치할 이유가 없다. [JetBrains CLion 도구 창](https://www.jetbrains.com/help/clion/tool-windows.html)

## 첫 화면 구성 제안

| 위치 | 평상시 | 선택하거나 추적할 때 |
|---|---|---|
| 상단 | 프로젝트·현재 계층 경로, 저장, 뷰 선택 | 보고 있는 리뷰 뷰와 숨긴 요소 수를 확인 |
| 왼쪽 | 인스턴스 트리와 블록·Combi·Sequential·포트 도구 | 트리 선택과 캔버스 선택을 동기화 |
| 중앙 | 직각 배선 캔버스. 중립색 신호와 가벼운 그리드 | 선택 경로만 강조. 그룹 선에 방향별 개수와 펼치기 제공 |
| 오른쪽 | 선택 항목에 맞는 속성 패널 | 블록은 노트, 포트는 방향·폭, net은 끝점, 묶음은 멤버 목록 |
| 하단 | 접힌 추적 결과 패널 | 경로 순서·비트 범위·경유 조건·클럭 경계·멈춘 이유 |

프로토타입에서는 같은 화면에서 세 작업을 시험한다. **FIFO 인스턴스 두 개를 식별하기**, **접힌 그룹에서 개별 신호까지 두 번 이내의 조작으로 열기**, **B를 숨긴 상태에서 직접 전달과 조건부 영향 구별하기**. 색을 제거해도 화살표·선 패턴·경유 라벨로 마지막 두 경로를 구분할 수 있어야 한다. 이 배치와 조작 횟수는 UI 연구 제안이며 제품 요구사항으로 확정하지 않았다.
