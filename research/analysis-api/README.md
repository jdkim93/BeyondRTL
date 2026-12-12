# Slang Analysis API 평가 · 2026-12-13

SiW의 기존 Top 파일 Import(ae75fee) 위에 있던 로컬 변경을 기준으로 조사했다. comparison.json, checks.json은 개선 전 기록이다. pyslang이 설치된 Python에서 이 폴더의 `python -B checks.py`를 실행하면 tests/fixtures/slang/mixed.json과 현재 작업 트리의 분석기로 comparison-after.json, checks-after.json을 만든다. 이 실험은 analog.partition의 오류 여부와 analog.model의 y 경계 입력을 비교한다. 실제 합성 후 Trace는 Rust의 mixed_regression_through_import_and_trace에서 별도로 검사한다.

## 도구 버전과 호환성

설치된 [pyslang 12.2.0](https://pypi.org/project/pyslang/12.2.0/)과 [YoWASP 0.71.0.0.post1285](https://pypi.org/project/yowasp-yosys/0.71.0.0.post1285/)는 조사 때 공식 최신 안정판으로 표시됐다. [Slang v12.2](https://github.com/MikePopoloski/slang/releases/tag/v12.2)와 [Yosys 0.71](https://github.com/YosysHQ/yosys/releases/tag/v0.71)도 확인했다. yowasp-yosys -V 결과는 0.71 b4c586fd3이다. yowasp-yosys -Q -p slang_version은 내장 Slang 12.1.0+42710c788, sv-elab 2cfcfbe388b1d8b32e4d31da3449db5bf747c00c을 보고했다. [별도 sv-elab 릴리즈](https://github.com/povik/sv-elab/releases/tag/2026-11-24)는 35b689f다.

pyslang과 합성기는 별도 프로세스이며 전처리된 텍스트가 경계를 통과한다. 같은 바이너리 인터페이스를 공유하지 않는다. 문법·정교화 결과의 차이는 여전히 가능하다. 내장 라이브러리만 바꾸지 않고 검증한 패키지 조합을 유지한다. 실제로 지원하는 입력은 두 단계가 모두 통과한 경우로 한정한다.

## 테스트

기존 21개 회로의 기대 입력을 그대로 사용했다. 결과는 순서대로 정확, 과대, 누락, 판정 보류다. 누락과 과대가 함께 발생하면 누락으로 분류했다.

- 기존 제품 혼합 경계 추출은 10 / 4 / 0 / 7이었다. 예전 별도 실험 스크립트의 18건과 구분한다.
- 개선 후 제품은 15 / 0 / 0 / 6이었다. 남은 6건은 검토가 필요한 입력으로 Import를 중단한다. 테스트의 review 항목에 각 사유를 기록했다.
- 프로시저별 readSet과 drivers를 조합한 경로는 12 / 6 / 3 / 0이었다. 누락은 task 출력, task 외부 쓰기, 명시적 클록이었다.
- timingControls와 getAnalyzedSubroutine, FlowAnalysis 상태 병합을 추가한 실험은 19 / 2 / 0 / 0이었다. 구조체 멤버와 동적 배열 쓰기에서 offset까지 포함했다. 이는 이 21개 예제에 한정한다.
- 별도 관찰 14개에는 중첩 task 반례가 있다. 한 단계만 호출을 따라가면 en과 code를 모두 놓친다. 연구용 알고리즘을 전체 제품에 그대로 적용할 수 없다.
- 두 번째 동일 인스턴스의 직접 getDrivers는 비었고 canonicalBody를 조회하자 같은 정의의 드라이버가 나왔다. DisableInstanceCaching을 준 실험에서도 이 동작을 관찰했다. 소속 경로는 원래 인스턴스를 사용해야 한다.
- Input, Output 사이를 미정의 모듈로 연결한 경우 Slang은 누락된 모듈의 출력 방향을 자동 복원하지 않았다. wire에 두 continuous driver가 있으면 진단이 없을 수 있다. 구동 구간의 교집합을 확인해야 한다.
- for(i=0;...)의 외부 변수 버전은 본문을 1회 방문했고 for(int i=1; i<8; i+=2)는 4회 방문했다. 방문 횟수만으로 완전 전개를 판단하지 않는다.

## 적용 구분

[AnalysisManager](https://sv-lang.com/classslang_1_1analysis_1_1_analysis_manager.html)는 드라이버 조회와 프로시저 분석을 제공한다. [AnalyzedProcedure](https://sv-lang.com/classslang_1_1analysis_1_1_analyzed_procedure.html)는 읽기 범위와 호출 및 타이밍 정보를 제공한다. [Python 바인딩](https://github.com/MikePopoloski/slang/blob/v12.2/bindings/python/AnalysisBindings.cpp)에서 FlowAnalysis의 분기 복사와 병합 콜백은 열려 있다. 데이터 의존성의 의미, 읽기와 쓰기 쌍의 범위 대응, 출력별 보수적 전파, 경계 복원은 SiW의 책임이다. 디지털 FF 및 비트 관계는 Yosys의 명시적인 셀·포트 연결로 검증한다.
