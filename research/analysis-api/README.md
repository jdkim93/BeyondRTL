# Slang Analysis API 평가 · 2026-12-13

SiW의 기존 Top 파일 Import(ae75fee) 위에 있던 로컬 변경을 기준으로 조사했다. comparison.json, checks.json은 개선 전 기록이다. pyslang이 설치된 Python에서 이 폴더의 `python -B checks.py`를 실행하면 tests/fixtures/slang/mixed.json과 현재 작업 트리의 분석기로 comparison-after.json, checks-after.json을 만든다. 이 실험은 analog.partition의 오류 여부와 analog.model의 y 경계 입력을 비교한다. 실제 합성 후 Trace는 Rust의 mixed_regression_through_import_and_trace에서 별도로 검사한다.

## 도구 버전과 호환성

설치된 [pyslang 12.2.0](https://pypi.org/project/pyslang/12.2.0/)과 [YoWASP 0.71.0.0.post1285](https://pypi.org/project/yowasp-yosys/0.71.0.0.post1285/)는 조사 때 공식 최신 안정판으로 표시됐다. [Slang v12.2](https://github.com/MikePopoloski/slang/releases/tag/v12.2)와 [Yosys 0.71](https://github.com/YosysHQ/yosys/releases/tag/v0.71)도 확인했다. yowasp-yosys -V 결과는 0.71 b4c586fd3이다. yowasp-yosys -Q -p slang_version은 내장 Slang 12.1.0+42710c788, sv-elab 2cfcfbe388b1d8b32e4d31da3449db5bf747c00c을 보고했다. [별도 sv-elab 릴리즈](https://github.com/povik/sv-elab/releases/tag/2026-11-24)는 35b689f다.

pyslang과 합성기는 별도 프로세스이며 전처리된 텍스트가 경계를 통과한다. 같은 바이너리 인터페이스를 공유하지 않는다. 문법·정교화 결과의 차이는 여전히 가능하다. 내장 라이브러리만 바꾸지 않고 검증한 패키지 조합을 유지한다. 실제로 지원하는 입력은 두 단계가 모두 통과한 경우로 한정한다.

## 테스트

기존 21개 회로의 기대 입력을 그대로 사용했다. 결과는 순서대로 정확, 과대, 누락, 판정 보류다. 누락과 과대가 함께 발생하면 누락으로 분류했다.

- 기존 제품 혼합 경계 추출은 10 / 4 / 0 / 7이었다. 예전 별도 실험 스크립트의 18건과 구분한다.
- 첫 개선 후 제품은 15 / 0 / 0 / 6이었다. 혼합 회로 확장 후 같은 21건에서 21 / 0 / 0 / 0을 확인했다. 이 점수는 지정된 y 출력의 입력 집합을 기준으로 한다.
- 프로시저별 readSet과 drivers를 조합한 경로는 12 / 6 / 3 / 0이었다. 누락은 task 출력, task 외부 쓰기, 명시적 클록이었다.
- timingControls와 getAnalyzedSubroutine, FlowAnalysis 상태 병합을 추가한 실험은 19 / 2 / 0 / 0이었다. 구조체 멤버와 동적 배열 쓰기에서 offset까지 포함했다. 이는 이 21개 예제에 한정한다.
- 별도 관찰 14개에는 중첩 task 반례가 있다. 한 단계만 호출을 따라가면 en과 code를 모두 놓친다. 연구용 알고리즘을 전체 제품에 그대로 적용할 수 없다.
- 두 번째 동일 인스턴스의 직접 getDrivers는 비었고 canonicalBody를 조회하자 같은 정의의 드라이버가 나왔다. DisableInstanceCaching을 준 실험에서도 이 동작을 관찰했다. 소속 경로는 원래 인스턴스를 사용해야 한다.
- Input, Output 사이를 미정의 모듈로 연결한 경우 Slang은 누락된 모듈의 출력 방향을 자동 복원하지 않았다. wire에 두 continuous driver가 있으면 진단이 없을 수 있다. 구동 구간의 교집합을 확인해야 한다.
- for(i=0;...)의 외부 변수 버전은 본문을 1회 방문했고 for(int i=1; i<8; i+=2)는 4회 방문했다. 방문 횟수만으로 완전 전개를 판단하지 않는다.

## 혼합 회로 후속 검증

기존 21건, [확장 49건](../../tests/fixtures/slang/mixed_extended.json), 별도 계층 2건을 Rust 회귀 테스트 네 개에서 검사한다. 계층 검사에는 원본 RTL을 제거한 후 JSON에서 실수 포트 타입을 복원하고 출력별 도달 관계를 대조하는 사례가 포함된다.

| 연구 항목 | 관찰과 적용 |
|---|---|
| 출력 인수 | Slang이 호출부에 생성하는 암시적 대입은 별도로 복귀 시 처리한다. 중첩, 반복 호출, 두 출력, 조건별 출력, inout과 단순 ref를 검사했다. |
| 외부 쓰기 | 호출부의 드라이버만 보면 모듈 변수에 대한 쓰기가 빠질 수 있다. 호출된 Task 본문까지 방문해 모듈 변수와 고정 비트 쓰기를 확인했다. |
| 배열 읽기 | 단일 인덱스, 0부터 시작하지 않는 범위, 동적 선택을 검사했다. 동적 읽기에는 선택 신호도 포함한다. |
| 구조체 | 실수 멤버별로 갱신해 한 멤버의 덮어쓰기가 다른 멤버에 이미 복사한 값에 영향을 주지 않는지 확인했다. |
| 동적 쓰기 | v[sel]을 쓴 뒤 v[0]을 읽으면 v[1]의 초기값은 제외한다. 뒤에 v[0]을 고정 대입하면 기존 선택 신호도 제외한다. |
| 상태와 피드백 | 클록, 비동기 리셋, 값 유지, 상호 피드백, 연속 nonblocking 대입과 blocking 복사를 비교했다. |

확장 사례 중 27건은 일반 또는 상태 경로, 15건은 보수적 전파, 1건은 Black Box, 6건은 의도한 중단이다. 중단 사유는 구동원 미확인, 배열 범위 밖 읽기, 동일 이벤트에서 디지털 출력 중복 갱신, 실수 계산과 무관한 디지털 충돌, 중복 초기화, 객체의 패키지 공유 변수 쓰기다. 시간 제어가 있는 예제의 통과는 지연의 수치적 모델링을 뜻하지 않는다.

### 실수 포트와 구동원 처리 직후의 공개 모델 재검사

원본 28개와 가공본 14개를 분리했다. 같은 Top Import 경로로 프로젝트를 저장하고 다시 연 다음 최상위 입력마다 Trace를 실행했다. 아래 숫자는 원본 기준이다. OpenTitan 4개는 기존 SYNTHESIS 설정에서 선택된 경로만 검사했다.

| 원본 | 이전 저장·재조회 성공 | 1~2번 반영 후 성공 | 처리 결과 |
|---|---:|---:|---|
| DAQ 및 AMS의 ADC, DAC, 상위 모듈 | 0 | 6 | 예상 입력·출력 쌍과 일치 |
| 이상적 DAC6 | 0 | 1 | 단일 구동 연결 확인. nettype 해석 함수는 미실행 |
| LPF, 보정 DAC6, 시스템 DAC6 | 0 | 3 | 내부 Black Box 포함. 최상위 쌍은 예상과 일치 |
| VSD PLL | 0 | 1 | Black Box로 인해 CLK에 VCO_IN과 ENb_CP도 포함 |
| OpenTitan | 4 | 4 | 기존과 동일 |
| 그 외 | 0 | 0 | 시간 단위 오류 5개, 구조체 경계 1개, 내부 격리 실패 1개, 기타 구문·해석 오류 6개 |

기대 경로 대조는 신호 단위다. 수치 응답과 이벤트 순서는 검증하지 않았다. 두 phase blender는 중복 구동 판정을 통과했지만 패키지 시간 단위가 일치하지 않아 중단했다. 로컬 재검사 기록은 `research/local/analog-public/ports-v2/summary.json`에 있다.

### 지연·이벤트·객체 분석 추가 후

원본 28개 중 16개가 저장 후 Trace까지 성공했다. 16개의 최상위 입출력 쌍이 각 모델의 예상 집합과 일치했다. 입력·출력 조합의 일치만 확인했으며 내부의 모든 경로를 검증하지 않았다. 기존 합성용 상수 출력 4개와 Black Box를 사용한 LPF 1개도 포함한다.

- VSD PLL의 CLK에서 REF 및 ENb_VCO가 남고 ENb_CP와 VCO_IN은 제외됐다.
- DragonPHY TDC 원본의 inv_out은 inv_in만 추적한다. ff_out과 xnor_out에서는 inv_in, ff_in, clk_phase_reverse, pstb가 모두 확인됐다.
- 시간 단위를 명시한 별도 DragonPHY 복사본 3개에서도 예상 쌍이 일치했다. inc_delay의 inc_del은 출력 지연만 바꾸지만 out에 도달한다.
- OpenTitan 동작 모드 4개 중 입력이 없는 vcc_pgd만 통과했다. 나머지 3개는 복수 초기화가 겹쳐 중단했다.

기록은 `research/local/analog-public/timing-v1/summary.json`에 있다. 이 단계에서는 Slang 재분석에 기본 시간 단위를 지정하는 실험을 위 집계에 포함하지 않았다.

### 시간 단위 통일과 매크로 설정 적용 후

[모델별 재검증 결과](preprocessor-results.md)에는 원본 28건과 가공본 14건을 각각 기본 미정의 설정과 `SYNTHESIS` 정의 설정에서 실행한 결과가 있다. 전체 회귀 테스트는 98개 통과, 실패 및 제외 0개다. 실행 인자로 프로젝트 매크로 값을 덮어쓴 경우의 Top 선택과 저장 후 Trace도 검사했다.

## 적용 구분

[AnalysisManager](https://sv-lang.com/classslang_1_1analysis_1_1_analysis_manager.html)는 드라이버 조회와 프로시저 분석을 제공한다. [AnalyzedProcedure](https://sv-lang.com/classslang_1_1analysis_1_1_analyzed_procedure.html)는 읽기 범위와 호출 및 타이밍 정보를 제공한다. [Python 바인딩](https://github.com/MikePopoloski/slang/blob/v12.2/bindings/python/AnalysisBindings.cpp)에서 FlowAnalysis의 분기 복사와 병합 콜백은 열려 있다. 데이터 의존성의 의미, 읽기와 쓰기 쌍의 범위 대응, 출력별 보수적 전파, 경계 복원은 SiW의 책임이다. 디지털 FF 및 비트 관계는 Yosys의 명시적인 셀·포트 연결로 검증한다.
