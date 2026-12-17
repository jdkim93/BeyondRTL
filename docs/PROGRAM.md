# SiliconWorks 프로그램 구조

[처음부터 따라 하기](WORKFLOWS.md) · [사용 가이드](USER_GUIDE.md) · [RTL 엔진과 검증 기록](RTL_ENGINE.md) · [초기 설계 기록](DESIGN_HISTORY.md)

SiliconWorks는 설계자가 그린 블록과 신호, 설계 의도를 적은 노트, RTL에서 추출한 영향 관계를 한 프로젝트에서 관리한다. **설계 의도는 저장한 프로젝트와 기능 노트가 기준이다.** 외부 LLM은 프로젝트 안의 지침과 CLI를 사용할 수 있다. 프로그램 안에 LLM을 실행하거나 RTL을 자동 생성하는 단계는 없다.

## 1. 실행 경로

```mermaid
flowchart TD
    E["SiliconWorks.exe"] --> G["GUI · Diagram / Registers / Trace"]
    E --> C["CLI · JSON 응답"]
    G --> P["메모리의 Project"]
    C --> S["저장된 프로젝트 또는 분석본"]
    S --> P
    P --> T["Rust Trace · 비트별 영향 경로"]
    G --> I["가져오기"]
    C --> I
    I --> R["RTL · Slang / Yosys / SiW"]
    I --> D["RDL · SystemRDL Compiler"]
    R --> N["새 설계 후보"]
    D --> M["레지스터 맵 후보"]
    N --> V["비교 및 검토"]
    M --> V
    V -->|"GUI에서 적용"| P
    P -->|"저장"| S
    N -->|"analyze --output"| A["새 분석용 JSON"]
```

[main.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/main.rs)는 명령행 조회를 먼저 처리한다. CLI는 창이나 그래픽 장치를 초기화하지 않는다. GUI 일반판은 OpenGL, 소프트웨어판은 Direct3D 12의 CPU 어댑터인 WARP를 선택한다. 두 빌드는 동일한 편집기, 분석기, 파일 형식을 사용한다.

GUI가 보는 설계에는 아직 저장하지 않은 편집이 포함된다. 별도 프로세스인 CLI는 디스크에 기록된 시점만 읽는다. 같은 결과를 대조하려면 먼저 저장하고 같은 프로젝트 경로와 전처리 설정을 사용한다.

## 2. 프로젝트의 소유 범위

```text
fctrl/
├── siliconworks/
│   ├── project.json     설계, 배치, 리뷰 상태, 노트, 가져온 RDL, 검토 이력
│   └── defines.f        사용자가 수정하는 RTL 전처리 옵션
├── rtl/                 RTL 소스와 헤더
├── rdl/                 SystemRDL 소스
└── .github/             SiW 제공 지침과 사용자별 추가 지침
```

- [project_files.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/project_files.rs)는 새 프로젝트의 폴더와 파일을 만든다. 루트에 `project.json`만 있는 기존 프로젝트도 지원한다. 실행 파일을 프로젝트에 복사할 필요가 없다.
- [project_guides.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/project_guides.rs)는 관리하는 여섯 경로만 갱신한다. 같은 경로에 적은 사용자 규칙은 덮어쓰므로 별도 파일에 둔다. RTL과 RDL 원본은 프로젝트 저장 대상에 포함되지 않는다.
- [disk.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/disk.rs)와 [external.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/external.rs)는 외부 변경이 안정될 때까지 기다린다. 유효한 변경이고 로컬 편집이 없으면 다시 읽는다. 잘못된 JSON이나 양쪽 편집이 감지되면 기존 도면을 유지한다. 저장 시에도 읽어 둔 디스크 상태와 대조한다.
- `analyze --output`은 새 JSON 하나를 만든다. 프로젝트의 노트와 검토 이력을 가져오지 않으며 기존 출력 파일을 덮어쓰지 않는다. `diff`는 저장이나 병합을 수행하지 않는다.

## 3. 설계 데이터 읽는 법

[model.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/model.rs)의 `Project`는 한 도면을 표현한다. 최상위 Project가 다른 도면의 라이브러리도 보유한다. 빈 선택 항목은 직렬화할 때 생략될 수 있다.

| JSON 위치 | 의미 | 확인할 코드 |
|---|---|---|
| `instances[id].definition` → `definitions[id]` | 인스턴스가 공유하는 종류, 포트, RTL 타입 | [model.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/model.rs) |
| `modules[rtl_type]` | 해당 인스턴스 내부의 도면. 타입이 있다는 사실만으로 내부 도면이 존재한다고 가정하지 않는다. | [hierarchy.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/hierarchy.rs) |
| `connections[]` | 송신·수신 인스턴스와 포트, 폭, 출발 비트 오프셋, 선택적 그룹 | [connection_index.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/connection_index.rs) |
| `logic_blocks[id]` | 수동 구성의 멤버·경계 바인딩 또는 가져온 블록의 입력별 영향 경로 | [logic_block.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/logic_block.rs) |
| `groups[id]` | 양 끝 블록, 표시 이름, 접힘 상태, 영구 ID. 실제 멤버는 각 배선의 `group`을 조회한다. | [signals.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/signals.rs) |
| `notes[id].children` | 인스턴스별 기능·검증 노트와 하위 인스턴스 노트 | [notes.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/notes.rs) |
| `hsr`, 하위 노트의 `hsr` | 요구사항, 판정 기준, 관련 포트·블록과 검증 노트 첨부 | [hsr.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/hsr.rs) |
| `rdl.sources[].items` | 가져온 레지스터와 필드의 주소, 권한, 리셋, 설명 | [rdl.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rdl.rs) |
| `layout`, `review` | 좌표, 숨김, 색상 등 화면 상태 | [review.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/review.rs) |
| `rtlReview` | 소스 경로와 Top별로 검토한 구조 정보와 유지 결정 | [rtl_changes.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl_changes.rs) |
| `audit` | 공유용 리뷰 사본에 남긴 지점 간 영향 관계 | [audit.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/audit.rs) |

### ID 세 종류

1. **도면 내부 숫자 ID**는 정의, 인스턴스, 포트 등을 찾는 키다. 예를 들어 한 배선의 수신 포트는 `to.instance`로 인스턴스를 찾고 그 정의의 `ports`에서 `id == to.port`인 항목을 찾는다. 배열 순번과 포트 ID는 다를 수 있다.
2. **CLI 경로 키** `@25/41#8`은 예시로, 상위 인스턴스 25 아래의 41번 블록과 8번 포트를 가리킨다. 키는 같은 저장본의 조회 결과에서 얻는다. RX와 TX가 한 RAM 정의를 재사용해도 경로와 노트가 각각 다르다.
3. **영구 ID** `siw_id`는 Logic Block과 Signal Group에서 RTL과 재대응할 때 사용한다. RTL에서는 각각 `siw_block_id`, `siw_group_id`로 기록한다. 같은 도면과 종류 안에서 고유해야 한다. 일반 포트와 모듈의 이름 변경까지 자동 추적하지 않는다.

### 배선과 화면의 차이

예를 들어 8비트 신호가 두 곳으로 갈 때 전체 폭 연결은 `source_lsb=0, width=8`, 중간 네 비트 연결은 `source_lsb=2, width=4`인 별도 배선이다. 수신 측은 로컬 비트 0부터 대응한다. RTL 범위가 `[0:7]`이면 오른쪽 인덱스 7이 로컬 비트 0이다. 실수 포트에는 슬라이스를 적용하지 않는다.

[router.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/router.rs)는 장애물을 피하고 유효한 기존 경로를 재사용한다. [wire_bridges.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/wire_bridges.rs)는 교차점을 그린다. 색상, 교차 표시, 숨김, 접힌 그룹의 대표선은 영향성 그래프에 새 배선을 만들지 않는다. 멤버가 없는 Signal Group은 두 블록 사이의 계획을 표현하며 Trace로 전파할 실제 신호가 없다.


## 4. RTL을 읽어서 도면을 만드는 과정

| 단계 | 입력과 처리 | 주요 구현 |
|---|---|---|
| ① 소스 선택 | Top 파일, 정의, include 경로를 고정한 뒤 Top 후보를 찾는다. GUI와 CLI가 같은 `TopImport::design`을 사용한다. | [frontend.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/frontend.rs), [defines.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/defines.rs) |
| ② 원본 구조 | Slang이 파라미터와 generate를 전개한다. 인스턴스별 포트, 직접 배선, 명시한 Logic Block 경계를 추출한다. | [analyze.py](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/analyze.py), [regions.py](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/regions.py), [wiring.py](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/wiring.py) |
| ③ 영향성 | Yosys의 `read_slang`으로 디지털 경로를 분석한다. 실수·시간 의존 모델은 SiW가 Slang의 분석 정보로 별도 처리한다. | [slang.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/slang.rs), [analog.py](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/analog.py), [mixed_flow.py](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/mixed_flow.py) |
| ④ 연결 복원 | 원본 배선을 해당 분석 포트의 비트에 대응시킨다. 제거된 신호의 리뷰 표시와 실제 연결을 분리한다. | [wiring.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/wiring.rs), [retention.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/retention.rs) |
| ⑤ 블록 구성 | 명시된 경계를 유지한다. 태그 없는 기본 로직은 직접 연결을 따라 묶는다. 공통 입력을 공유하는 것만으로 묶지 않는다. | [grouping.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/grouping.rs), [outline.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/outline.rs) |
| ⑥ 저장 후보 | 블록 경계 사이의 비트 대응, 순차 경유 정보, 불확실성을 `paths`에 저장한다. Signal Group을 배선에 연결하고 구조를 검사한다. | [logic_block.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/logic_block.rs), [signals.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl/signals.rs) |

**공통 연산 예시.** `read`와 `write`가 각각 `addr == 8'h10`을 계산한다면, 구현 내부에서 비교기가 공유되어도 원본이 두 블록에 `addr`를 직접 연결한 사실은 유지해야 한다. `read` 출력이 `write`의 입력이라고 해석하면 가짜 경로가 생긴다. 이런 오류는 블록 이름, 입력 포트, 직접 배선, 저장 후 Trace를 함께 검사해야 찾을 수 있다.

독립 실행형 `slang-netlist`는 필요 없다. Slang을 찾지 못한 환경에서는 제한된 기존 분석 경로가 사용될 수 있다. 경고와 전처리 지원 여부를 확인한다. Slang이 설치된 상태에서 분석이 실패한 경우에는 오류를 먼저 해결한다. [혼합 모델과 미지원 경계](RTL_ENGINE.md)를 참고한다.

## 5. 저장본에서 Trace를 계산하는 과정

[trace.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/trace.rs)의 Graph는 각 포트를 인스턴스 경로와 포트 ID로 구분한다. 직접 배선, 계층 경계, 로직 내부 영향 관계를 서로 다른 간선으로 다룬다. [lanes.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/trace/lanes.rs)와 [audit.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/audit.rs)의 비트 대응 정보로 한 입력 비트가 도달할 수 있는 출력 범위를 결정한다.

- **From만 지정**하면 시작 비트에서 순방향으로 방문한다. 이미 처리한 포트와 비트의 조합을 기록해 순환 경로를 처리한다.
- **From과 To를 지정**하면 먼저 도착 비트에서 역방향으로 도달할 수 있는 범위를 구한다. 그 범위에서만 시작 비트의 순방향 경로를 찾는다.
- **직접 배선 확인**은 `connections`를 쓴다. **입력에 따라 어느 출력이 달라질 수 있는지 확인**할 때는 `trace`를 쓴다. 한 포트가 연결되어 있어도 상수 출력에는 영향이 없을 수 있다.
- **미구동·미사용·빈 블록**에서는 확인된 경로만 유지한다. 예를 들어 `y = a & enable`에서 enable의 구동원이 없어도 a에서 y로 가는 경로는 남을 수 있다. 미구동 입력에 존재하지 않는 Driver를 만들지 않는다.
- **Black Box**의 입출력 경계를 알면 가능한 영향을 보수적으로 표시한다. 혼합 모델은 분석 가능한 범위와 불확실성을 구분하며, 경계도 정할 수 없으면 가져오기를 중단한다.

`reachable=true`는 저장된 그래프에서 경로가 존재한다는 뜻이다. 특정 시점에 신호가 바뀐다거나 두 논리식이 동등하다는 증명은 아니다. `uncertain_edges`는 결과에 포함된 불확실한 간선 수다. `incomplete_fanin`은 결과 포트에 불완전한 입력 근거가 있는지 나타낸다. 일부 경로가 불확실하다고 해서 모든 경로가 불확실하다는 뜻은 아니다.

## 6. 재가져오기와 검토

[rtl_identity.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl_identity.rs)는 도면별 ID와 이름을 대응시킨다. [rtl_changes.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rtl_changes.rs)는 모듈, 블록, 포트, 드라이버, 영향 경로, 그룹 구성 등을 비교한다. 한쪽에만 있는 블록은 여러 포트 차이를 한 항목으로 나타낼 수 있다. 동일 정의를 쓰는 여러 인스턴스의 내부 변경은 정의 단위로 집계한다.

기존 검토 기록이 있으면 이전 RTL과 당시 유지한 설계 값을 각각 현재 값과 비교한다. 양쪽이 바뀐 경우에는 충돌 여부를 검토한다. 기록이 없으면 차이만으로 변경 주체를 알 수 없다. [import_review.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/import_review.rs)에서 적용 전 영향을 미리 확인하고 [followup.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/followup.rs)가 검토할 노트를 표시한다. RDL도 기존 소스의 같은 종류와 경로를 기준으로 맵을 갱신한다.

## 7. 유지보수 시 확인할 곳

| 수정하려는 동작 | 진입점 | 함께 확인할 사례 |
|---|---|---|
| 포트·배선 편집 | [inspector.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/inspector.rs), [model.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/model.rs) | 폭 축소, 한 신호의 여러 수신처, Undo 후 재저장 |
| 노트·HSR | [note_pick.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/note_pick.rs), [hsr.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/hsr.rs) | 재사용 모듈의 노트 분리, 검증 노트 삭제 |
| 레지스터 | [rdl_extract.py](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/rdl_extract.py), [registers.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/registers.rs) | 반복 그룹, 필드 설명, 변경 후 참조 |
| Trace 화면 | [trace_view.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/trace_view.rs), [trace_display.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/editor/trace_display.rs) | 포트별 Driver·Load와 전체 경로의 구분 |
| CLI와 외부 LLM 지침 | [cli.rs](https://github.com/jdkim93/SiliconWorks/blob/v0.10.0/src/cli.rs), [cli/](https://github.com/jdkim93/SiliconWorks/tree/v0.10.0/src/cli/), [project_guides/](https://github.com/jdkim93/SiliconWorks/tree/v0.10.0/src/project_guides/) | 동일 입력의 GUI 비교 결과, 페이지 제한, 오류 종료 코드 |

Windows 빌드 방법은 [사용 가이드](USER_GUIDE.md#소스에서-빌드)에 있다. 테스트는 저장본만 필요한 경우와 RTL·RDL 도구가 필요한 경우를 구분한다. `cargo test --locked cli::`는 일반 CLI 테스트를 실행한다. RTL 도구를 준비한 후 `cargo test --locked cli:: -- --include-ignored`로 원본 분석과 영구 ID 변경까지 검사한다. OpenC906은 별도의 로컬 입력이 필요한 선택 검증이다.
