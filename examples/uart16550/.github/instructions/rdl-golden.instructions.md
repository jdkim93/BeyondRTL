---
applyTo: '**/*.rdl'
---
# Golden 레지스터 문서용 SystemRDL 작성 규칙

RDL 원본은 문서와 SiliconWorks가 함께 읽는다. 설계자가 제공한 주소·폭·권한·초기값·설명을 보존한다. 앱이 가져오는 project.json 카탈로그는 원본의 일부만 담으므로 카탈로그에서 문서 전용 속성이 빠져도 기존 RDL의 속성이나 인스턴스 대입을 유지한다. 예제의 이름, 베이스와 동작은 해당 IP의 실제 사양으로 바꾼다.

## 문서 생성기의 속성 계약

아래는 프로젝트의 사용자 정의 속성이다. 독립 컴파일 단위마다 사용하는 속성의 선언을 포함하거나 공통 선언을 한 번 포함한다. Golden 변환기는 reg용 doc_heading 선언을 요구하며 각 레지스터의 값 대입은 선택 사항이다.

| 속성 | type / component | 문서 출력과 생략 규칙 |
| --- | --- | --- |
| doc_heading | string / reg | 상세 절 제목. 생략하면 reg의 name |
| doc_heading_symbol | string / reg | 절 제목의 괄호 안 Symbol. 생략하면 레지스터 인스턴스명 |
| doc_map_title | string / reg | Field Map 표 제목. 생략하면 “레지스터 (그룹)”. 채널별 표가 필요하면 생략하거나 서로 다른 제목 지정 |
| doc_remark | string / reg | Register Map의 Remark. 적용 범위·설정 전제 등 레지스터 인스턴스별 비고 |
| doc_desc_title | string / field | 필드 상세 설명 표 제목. 생략하면 필드 인스턴스명과 field의 name을 조합 |
| doc_internal_only | longint unsigned / all | 내부 전용 표시. reg에 0x1이면 레지스터 전체, field에서는 필드의 최하위 비트 기준 상대 마스크. 표시된 항목과 비트를 원본과 맵에 유지 |
| doc_intro | string / addrmap | Registers 절의 도입 문단 |
| region_size | longint unsigned / regfile | 그룹 전체 크기(바이트). 시작·중간·마지막 레지스터 뒤에서 그룹 끝까지의 주소 공백을 Reserved 행으로 출력 |
| ns_base_addr | longint unsigned / addrmap | 제공된 Non-secure 베이스. 외부 --config에 값이 있으면 설정 주소 적용 |
| s_base_addr | longint unsigned / addrmap | 제공된 Secure 베이스. 외부 --config에 값이 있으면 설정 주소 적용 |

선언 예시는 `property doc_heading { type = string; component = reg; };`이다. addrmap의 name은 맵 이름, reg의 name은 Register Map의 Register Name, 레지스터 인스턴스명은 Symbol이다. regfile 인스턴스명이 그룹명이며 @ 값은 부모 기준 바이트 오프셋이다. addrmap 직속 레지스터도 허용한다. 절대 주소는 선택한 베이스와 경로상의 각 @ 오프셋의 합이다. 베이스가 주어지지 않으면 IP 기준 오프셋으로 기록한다.

## 절·표·본문

- 최종 (doc_heading, doc_heading_symbol) 쌍이 같은 레지스터를 한 상세 절로 묶는다. 그 절 안에서 명시적으로 같은 doc_map_title을 지정한 경우에만 대표 Field Map 하나를 출력한다. 동일한 타입을 반복 배치한 CH0.CTRL / CH1.CTRL도 주소·참조 경로는 각각 유지한다.
- IOCA.IOFSR2와 IOCB.IOFSR2처럼 절과 Symbol이 같아도 필드 구성이 다르면 표 제목을 구분하거나 생략한다. 필드 폭, 리셋값, 비트 위치는 각 인스턴스의 정의를 사용한다.
- Golden의 Field Map은 32비트 단위이며 미정의 비트의 이름은 공란이다. 주소 공백의 Reserved 행과 구분한다. 발췌 예제에서 생긴 주소 공백을 실제 IP의 예약 동작으로 단정하지 않는다.
- field.name은 짧은 표시명이다. 상세 표는 field.desc가 있을 때 생성된다. desc에 동작, 값별 의미, 중요한 쓰기/읽기 효과를 쓰고 문단과 줄바꿈을 보존한다. Golden은 reg.desc를 별도 문단으로 출력하지 않는다. reg.desc에만 적은 필수 필드 동작은 Golden 상세 표에 나오지 않는다. SiliconWorks용 레지스터 설명이 있으면 reg.desc에 적는다.
- 인스턴스별 속성 대입 예시는 `CTRL->doc_remark = "Configure before enabling.";`, `CTRL.EN->name = "Operation enable";`, `CTRL.EN->desc = "0: Disable. 1: Enable.";`이다. 다른 필드 이름까지 열거한 doc_desc_title은 표시 문자열이다. 해당 문장을 다른 필드에 자동 복제하지 않는다.
- TRIM[3:2]에 doc_internal_only = 0x2이면 상대 bit 1, 즉 레지스터 bit 3에만 표시한다. DEBUG->doc_internal_only = 0x1이면 레지스터 전체에 표시한다. 내부 전용 여부와 SW 접근 권한은 독립적이다.

## 두 예시로 결과 대조하기

| 예시 | 기대 결과 |
| --- | --- |
| IOC의 IOCA / IOCB | IOCA는 +0x00, IOCB는 +0x20. 각 그룹의 IOSMR @ 0x10은 IP 기준 +0x10 / +0x30이다. IOCA_R_SMR은 [19:0], reset 0xFFFFF이고 IOCB_R_SMR은 [16:0], reset 0x1FFFF이다. IOFSR2는 IOCA의 네 필드와 IOCB의 한 필드를 별도 표에 보인다. |
| DEMOCTRL의 CH0 / CH1 | CH0 @ 0x10, CH1 @ 0x20에 CTRL @ 0x04를 반복 배치한다. NS 베이스가 0x40000000이면 두 절대 주소는 0x40000014 / 0x40000024, S 베이스가 0x50000000이면 0x50000014 / 0x50000024이다. 같은 절에서 같은 명시 제목 "CTRL (CH0 / CH1)"을 사용하면 대표 표는 하나다. STATUS와 DEBUG는 addrmap 직속 레지스터다. |

## 접근 동작과 확인

- 필드마다 사양의 sw와 reset, 필요한 hw를 지정한다. SW 기본 권한 r / w / rw는 RO / WO / RW, w1 / rw1은 한 번 쓰기를 뜻한다. na는 해당 컴포넌트와 속성이 허용할 때만 사용한다.
- onread의 rclr / rset / ruser는 읽을 때 clear / set / 사용자 정의 동작이다. onwrite의 woclr / woset / wot는 1을 쓴 비트, wzc / wzs / wzt는 0을 쓴 비트의 clear / set / toggle이다. wclr / wset은 쓴 값과 무관한 clear / set, wuser는 사용자 정의 동작이다.
- Golden의 Access 열은 onwrite를 자동으로 W1C/W0C로 변환하지 않는다. 예를 들어 `sw = rw; onwrite = woclr;`와 함께 desc에 “W1C: Write 1 to clear the interrupt flag.”를 명시한다. wzc도 W0C 의미를 명시한다. “Write 1 to start”는 시작 명령이며 W1C를 뜻하지 않는다. 사용자 정의 동작은 설계자가 제공한 의미를 본문에 쓴다.
- 작성한 최상위 addrmap을 독립 컴파일하고 인스턴스 경로별 오프셋, 폭, 초기값, 접근 효과를 대조한다. Golden 결과에서 절 묶음, 대표/개별 표, Reserved 행, 상세 본문과 내부 표시를 확인한다. SiliconWorks에서는 같은 원본 경로로 Import SystemRDL 후 변경 내용을 검토하고 저장한다. 노트가 참조하는 이름과 경로는 설계가 허용하는 한 유지한다.
