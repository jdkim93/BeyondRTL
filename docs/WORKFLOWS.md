# SiliconWorks 0.11.0 실습 가이드

[화면으로 보는 15단계](../README.md) · [기능별 사용법](USER_GUIDE.md) · [프로그램 구조](PROGRAM.md) · [RTL 분석 범위](RTL_ENGINE.md)

처음 사용하는 사람은 **1 → 2 → 3**을 따라 하면 저장된 설계에서 신호를 추적하고 새 블록을 작성할 수 있다. RTL을 새로 분석하려면 **4 → 5**, 외부 LLM과 함께 설계를 수정하려면 **6**을 참고한다.

## 1. 실행 환경과 첫 프로젝트

| 하고 싶은 작업 | 준비물 |
|---|---|
| 저장된 프로젝트 편집, 노트·Registers·Trace 조회 | Windows x64 실행 파일과 프로젝트 |
| GPU 없는 PC, 원격 데스크톱에서 OpenGL 초기화 실패 | Software ZIP과 Windows의 Direct3D 12 WARP |
| 새 RTL 분석, `diff --rtl` | Python 3.12 x64와 [RTL 도구 설치](RTL_ENGINE.md#windows에서-실행하기) |
| 새 RDL 맵 분석, `diff --rdl` | Python과 [systemrdl-compiler 설치](USER_GUIDE.md#systemrdl과-노트) |

[Release](https://github.com/jdkim93/SiliconWorks/releases/tag/v0.11.0)에서 **SiliconWorks-Windows-x64.zip** 또는 **SiliconWorks-Windows-x64-Software.zip** 한 개를 선택한다. 별도 폴더에 압축을 풀면 두 종류 모두 실행 파일 이름이 `SiliconWorks.exe`다. 둘 다 보관할 때는 서로 다른 폴더에 푼다. 저장소 소스 ZIP에는 실행 파일이 들어 있지 않다.

1. 실행 후 **File → Open Project**에서 `examples/uart16550` 폴더를 선택한다. 저장된 예제를 여는 단계다. RTL을 가져오면 다른 결과가 열릴 수 있다.
2. 왼쪽에서 `uart_top` 아래 `regs`를 더블클릭한다. 내부 도면에서 `i_uart_sync_flops`의 위치만 찾으려면 트리에서 이름을 한 번 클릭한다. 다른 도면에 있을 때는 우클릭 후 **Find in parent drawing**을 사용한다.
3. 휠로 확대하고 가운데 버튼을 누른 채 드래그한다. 위치를 잃으면 **Fit**을 사용한다. 삼각형은 트리를 펼치거나 접는다. Logic과 FF 필터는 보이는 항목을 바꾼다.
4. `$inputs`는 외부에서 들어오는 포트, `$outputs`는 외부로 나가는 포트를 모아 보여준다. 내부 도면에서 입력이 신호를 보내는 쪽으로 그려지는 이유다. `$decode` 같은 이름은 Logic Block일 수 있다. 트리 아이콘과 Properties로 종류를 확인한다.

아래 PowerShell 예제는 **압축을 푼 루트**에서 시작한다. 소스 작업 트리에서 실행할 때만 첫 줄의 경로를 `./dist/SiliconWorks.exe`로 바꾼다. GUI 실행 파일의 표준 출력을 받기 위해 파이프를 사용한다. 달러 기호가 있는 이름은 작은따옴표로 감싼다.

```powershell
$sw = (Resolve-Path './SiliconWorks.exe').Path
$uart = (Resolve-Path './examples/uart16550').Path
& $sw --help | Out-String
& $sw inspect $uart 'uart_top/regs' --limit 5 | Out-String
```

## 2. UART에서 연결과 영향 범위 구분하기

### FIFO에 쓰기를 요청하는 경로

**Trace**에서 아래 From과 To를 지정한다. 두 끝을 알고 있다면 To를 먼저 선택해도 된다. From만 지정하면 전체 도달 범위가 커질 수 있다.

| 선택 | 예제에 저장된 포트 |
|---|---|
| From | `uart_top/regs/transmitter.tf_push` |
| To | `uart_top/regs/transmitter/fifo_tx/tfifo.we` |

경로의 포트를 클릭하고 **D**로 구동원, **L**로 부하를 한 단계 펼친다. 짧은 선을 더블클릭하면 해당 쪽의 연결만 보인다. 블록 본체를 누르면 여러 포트의 이웃을 펼친다. **Reset expansion**으로 추가한 이웃을 제거한다. 회색으로 펼친 이웃을 From → To 경로와 구분한다.

```powershell
$from = 'uart_top/regs/transmitter.tf_push'
$to = 'uart_top/regs/transmitter/fifo_tx/tfifo.we'
$wire = & $sw connections $uart $from --driver | Out-String | ConvertFrom-Json
$wire.incoming.from.path
$path = & $sw trace $uart $from $to --reachable | Out-String | ConvertFrom-Json
$path | Select-Object reachable, uncertain_edges, incomplete_fanin
& $sw trace $uart $from --summary --limit 10 | Out-String
```

첨부된 **저장본**에서는 직접 구동원이 `uart_top/regs/adff_34.Q`이고, RAM 쓰기 허용 포트까지 도달한다. 결과의 `uncertain_edges=0`은 선택 경로에 추정 간선이 없다는 뜻이다. 동시에 `incomplete_fanin=true`이면 상류 입력 정보가 불완전하다. 필요한 구동원을 추가로 확인한다. 이 결과만으로 모든 사이클에서 RAM 쓰기가 발생한다고 볼 수 없다.

### 레지스터 필드에서 검증 노트까지

1. **Registers**에서 `debug2`를 검색한 후 `rx_count` 필드를 선택한다. 우측에 상위 레지스터 설명과 필드 설명이 있는지 확인한다. 원본에 없는 설명은 비어 있을 수 있다.
2. **Referenced by**에서 `FIFO 개수와 상태 분리` 검증 노트를 연다. RX 개수와 비교할 신호를 확인한다.
3. CLI로 같은 항목을 찾을 때는 반환된 키를 재사용한다. 저장본의 `uart16550.debug2.rx_count`는 주소 `0x0C`, 비트 `[16:12]`, 접근 권한 RO다.

```powershell
$map = & $sw registers $uart 'debug2.rx_count' | Out-String | ConvertFrom-Json
$field = $map.items[0]
$field.item
& $sw references $uart $field.key | Out-String
& $sw search $uart 'FIFO' --type note --limit 5 | Out-String
```

`references`는 저장된 명시적 참조를 찾는다. 본문에 이름만 적은 경우에는 `search`도 사용한다. 키는 독립적으로 새로 가져온 설계에서 다시 조회한다.

## 3. 빈 설계에서 신호와 노트 만들기

**File → New Project**에서 별도의 빈 `fctrl` 폴더를 선택한다. 실습 예제와 다른 위치에 만들면 원본을 유지할 수 있다.

| 순서 | 조작 | 확인할 결과 |
|---|---|---|
| 1 | **2**로 송신 모듈 `source`, 수신 모듈 `full`과 `upper`를 배치한다. **1**로 선택해 이름을 정한다. | 세 인스턴스가 독립적으로 이동한다. |
| 2 | **6**으로 source의 오른쪽을 클릭해 출력 `data`를 만든다. full과 upper의 왼쪽에는 입력을 만든다. Properties에서 각각 8, 8, 4비트로 설정한다. | 출력 한 개, 입력 두 개가 생긴다. |
| 3 | **7**로 출력과 각 입력을 차례로 연결한다. 선을 선택하고 **Receivers → upper → Source [MSB:LSB]**에서 7과 4를 넣고 **Apply**한다. | full은 전체 폭, upper는 상위 4비트만 받는다. 5와 2로 바꾸면 중간 4비트를 받는다. |
| 4 | **8**로 source와 upper를 골라 `ctrl` 그룹을 만든다. 신호를 나중에 만들려면 빈 상태로 둔다. | 실선 멤버가 없어도 계획한 두 블록과 이름이 저장된다. **New member**로 포트와 배선을 추가하거나 **Include**로 기존 선을 묶는다. |
| 5 | **3**으로 Logic Block을 놓고 `decode`로 이름을 정한다. 기능 노트에 'valid와 ready가 동시에 1이면 다음 클럭에 grant를 올린다'고 적는다. | 내부 회로가 없어도 기능을 기록할 수 있다. 빈 블록의 입력에서 출력으로 동작을 추정하지 않는다. |
| 6 | 필요한 경우 **4**와 **5**로 Combi와 Sequential을 배치하고 **Edit members**와 **Internal port bindings**로 경계를 연결한다. | 수동 그룹은 펼쳐서 멤버와 연결을 확인할 수 있다. RTL에서 요약한 그룹에는 내부 셀이 없을 수 있다. |

**Ctrl+S**로 저장하고 다시 연 뒤 Receivers에서 두 수신처의 범위를 비교한다. 폭을 줄여 사라진 연결은 폭을 다시 키워도 복구되지 않는다. 편집 직후라면 **Ctrl+Z**로 되돌린다.

### 기능과 검증 기록 분리하기

- **Function** 노트에서 `i`와 Tab으로 `inputs.`를 완성하고, 후보를 선택한 뒤 Tab으로 실제 참조를 넣는다. 아직 없는 로직은 **Create unimplemented reference**를 사용한다. 주황색 F를 확인하고 구현 후 **Link in drawing**으로 연결한다.
- **Verification** 노트에는 실제 대상을 연결하고 관측 조건과 기대 결과를 적는다. 예를 들어 'valid=1, ready=0으로 한 사이클 유지한 뒤 다음 상승 에지 직후 grant=0을 확인'처럼 판정할 수 있게 작성한다.
- 노트 편집 중 **F1**은 현재 도면, **F2**는 모듈 내부, **F3**은 레지스터에서 참조를 고르는 상태로 전환한다. **Esc**로 취소한다. 일반 탐색에서 F2는 내부 진입, F3은 Registers 열기, F1은 도면 복귀 또는 상위 이동이다.
- **9**로 HSR을 놓고 Requirements와 Criterion을 작성한다. **Link module or port…**로 관련 대상을 지정하고 검증 노트를 첨부한다. 증거를 확인한 후 **Satisfied**를 직접 표시한다. 경로가 있다는 사실만으로 판정이 완료되지는 않는다.


## 4. RTL을 독립적으로 분석하고 비교하기

배포 폴더의 PowerShell에서 `./scripts/install-rtl.ps1`을 한 번 실행한다. 아래 실습은 임시 폴더를 사용한다. 실제 프로젝트에서는 예시 ID 대신 설계의 `siw_id`를 사용한다.

```powershell
$demo = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
$rtl = Join-Path $demo.FullName 'control.sv'
$saved = Join-Path $demo.FullName 'before.json'
@"
module control (
    (* siw_group="ctrl", siw_group_id="g_ctrl_01" *) input logic valid,
    (* siw_group="ctrl", siw_group_id="g_ctrl_01" *) input logic ready,
    input logic clk, output logic grant
);
    logic fire;
    (* siw_block="decode", siw_block_id="b_decode_01" *) assign fire = valid & ready;
    (* siw_block="decode", siw_block_id="b_decode_01" *) always_ff @(posedge clk) grant <= fire;
endmodule
"@ | Set-Content -LiteralPath $rtl -Encoding ascii

& $sw analyze $rtl --top control --output $saved | Out-String
& $sw inspect $saved --id g_ctrl_01 | Out-String
& $sw inspect $saved --id b_decode_01 --details | Out-String
& $sw trace $saved 'control/$inputs.valid' 'control/$outputs.grant' --reachable | Out-String
```

**예상 결과**는 Logic Block 1개, Signal Group 1개, 배선 4개다. `ctrl`에는 두 멤버가 있다. `$decode`의 입력 중 clk는 FF clock, valid와 ready는 FF data로 표시된다. valid에서 grant까지 도달하며 불확실한 간선은 0개다.

두 문장의 블록 이름을 함께 변경하고 영구 ID는 유지한다.

```powershell
$source = Get-Content -Raw -LiteralPath $rtl
$source.Replace('siw_block="decode"', 'siw_block="accept"') |
    Set-Content -LiteralPath $rtl -Encoding ascii
$delta = & $sw diff $saved --rtl $rtl --details | Out-String | ConvertFrom-Json
$delta.summary
$delta.changes | Select-Object label, siw_id, renamed, project_pointer
```

`summary.total=1`, `summary.renamed=1`이 예상된다. `b_decode_01`이 같은 블록임을 확인하고 `project_pointer`가 가리키는 기존 위치를 살펴본다. 이 명령은 기존 설계 이름을 변경하지 않는다. 일반 모듈과 포트의 이름 변경은 이 방식으로 항상 대응되지 않는다.

### 어떤 비교를 사용할까?

| 목적 | 명령 또는 화면 | 주의점 |
|---|---|---|
| 최신 RTL과 대조 | `diff PROJECT --rtl TOP_FILE` | 원본을 재분석한다. 경고, Top, define, include 조건을 확인한다. |
| 동일 분석을 반복 조회 | `analyze TOP_FILE --output NEW_JSON` 후 `diff PROJECT --analysis NEW_JSON` | 기존 파일을 덮어쓰지 않는다. 분석 이후 RTL 변경, 컴파일 경고, 이전 검토 이력은 포함되지 않는다. |
| 특정 모듈의 변경 위치 확인 | 위 비교에 `--scope 'uart_top/regs' --details --limit 20` 추가 | 실제 인스턴스 경로를 넣는다. 재사용 모듈은 공유 정의 기준으로 비교한다. |
| 프로젝트에 선택 반영 | **File → Import RTL…** | 적용 후 원본 프로젝트에서 저장한다. |
| 레지스터 변경과 노트 영향 | `diff PROJECT --rdl FILE --details` | `known_source`가 false면 경로 차이로 새 맵으로 인식됐는지 확인한다. |

**UART 예제의 차이 해석.** 배포된 프로젝트는 내부 셀이 많은 기존 방식의 저장본이다. 이 버전에서 같은 `uart_top.v`를 분석하면 Logic Block으로 요약된 도면을 얻는다. 검증 당시 기존 저장본과의 차이는 4,369건, 새로 분석한 저장본과 같은 RTL의 차이는 0건이었다. 차이 개수만으로 결함 수를 판단할 수 없다. 엔진·헤더·매크로와 분석 시점을 확인한다. 입출력 의존성이 같아도 논리 기능이 다를 수 있으므로 비교 결과가 0건이어도 기능 검증은 별도로 수행한다.

## 5. 변경 사항을 적용하고 노트를 정리하기

1. **현재 프로젝트를 저장**한다. 실험용 사본이 필요하면 **Save As Project**를 사용한다. RTL과 RDL 원본은 별도로 복사한다.
2. **File → Import RTL…**에서 Top이 선언된 파일을 선택한다. 매크로와 헤더 경로를 확인하고 **Import**를 누른다. `SYNTHESIS`는 기본적으로 정의되지 않는다. 여러 후보가 있으면 원하는 Top을 고른다.
3. **RTL import diagnostics**에서 누락된 정의, 미구동 신호, 혼합 모델의 추정 범위를 확인한다. 경계가 불명확해 중단됐다면 지목된 선언과 연결을 먼저 수정한다.
4. **Compare with original project**에서 항목을 선택한다. **Preview RTL changes**로 배선 교체, 삭제, 포트 축소와 노트 영향을 확인한 뒤 **Apply**한다. 기존 설계를 유지하기로 결정하면 **Keep project**, 아직 판단하지 않았으면 **Decide later**를 사용한다.
5. 일치하는 항목만 검토 기준으로 남기려면 **Record matching items**를 사용한다. **Include reviewed**로 이전 결정을 다시 확인한다. Undo와 Redo로 결정을 되돌리거나 다시 적용할 수 있다.
6. **Return to original project**로 돌아가 **Follow-ups**를 연다. 사라진 대상은 **Replace reference**로 바꾸거나 **Unlink**로 텍스트만 남긴다. 검토를 마친 후 **Mark reviewed**를 누르고 **Ctrl+S**로 저장한다.

RDL은 **File → Import SystemRDL**에서 주소 맵 파일을 고른다. 같은 경로의 기존 맵이라면 변경 필드와 영향을 받는 노트를 확인하고 적용한다. 레지스터와 필드 설명은 Registers에서 각각 선택해 확인한다. 문서 생성용 추가 속성은 [Golden RDL 작성 규칙](../.github/instructions/rdl-golden.instructions.md)을 참고한다.

## 6. 외부 LLM과 함께 작업하기

VS Code에서 프로젝트 루트를 연다. `.github/copilot-instructions.md`가 안내하는 경로별 지침과 [CLI 사용법](../src/project_guides/siliconworks-cli.instructions.md)을 사용한다. 프로젝트를 열 때 SiW가 관리하는 여섯 파일은 갱신되므로 팀의 규칙은 별도 파일에 둔다.

> 프로젝트의 기능 노트와 ctrl 그룹을 읽고 grant를 생성하는 RTL을 작성해줘. 기존 Logic Block과 Signal Group의 영구 ID를 유지해. 구현 후 RTL을 분석해서 구조 차이와 검토할 노트를 알려줘. 이번에는 project.json을 수정하지 마.

설계 의도 자체를 바꾸려면 먼저 명세를 바꾼다. 구현 세부사항은 RTL에서 구체화하고 필요한 시점에만 설계와 동기화한다. 외부 편집기가 JSON을 바꾸는 동안 로컬 변경도 있으면 **Save local copy…**로 보존하거나 **Reload disk version**으로 디스크 버전을 채택한다.

### 진단과 복구

| 관찰한 현상 | 다음 확인 |
|---|---|
| `validate`가 `valid=true`인데 미완성 항목이 있다 | `errors`는 구조 오류, `incomplete`는 연결할 부분이다. `examples/request-controller`의 보조 인스턴스에는 의도적으로 미연결 두 건이 있다. |
| `inspect --id`에 후보가 여러 개다 | `--scope`로 소유 모듈의 인스턴스 경로를 지정한다. 일반 포트는 `inspect`가 반환한 키로 조회한다. |
| 목록이 일부만 나온다 | `pages`의 total, returned, truncated를 확인한다. `--limit 20 --offset 20`으로 다음 20개를 읽는다. 각 목록에 독립적으로 적용된다. |
| 연결은 있는데 To에 도달하지 않는다 | `connections --driver`와 `--load`로 방향과 범위를 확인한다. `trace`에서 `--from-bits 7:4 --to-bits 0`처럼 실제 포트에 맞게 지정한다. |
| CLI가 오류 JSON을 반환한다 | PowerShell에서 `$LASTEXITCODE`를 확인한다. 입력 오류나 유효성 검사 실패는 1이다. 차이가 있다는 사실만으로 실패하지 않는다. |
| 설계를 공유하고 싶다 | 편집용은 프로젝트 전체 폴더를 전달한다. 제한된 리뷰에는 **Export Review Copy…**를 쓰고 검증 노트와 HSR 본문에 공개할 수 없는 정보가 남았는지 확인한다. |
