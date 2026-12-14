# RTL 전처리 설정별 공개 모델 검증

공개 원본 28건과 가공본 14건을 각각 기본 설정과 `+define+SYNTHESIS`를 넣은 프로젝트에서 가져왔다. 같은 원본을 가공한 모델과 그 하위 모듈을 별개로 집계했다. 전체 RTL에 대한 지원율로 일반화하지 않는다.

Top 선택, Slang과 Yosys 분석, 프로젝트 저장 및 재로드, 최상위 Trace를 차례로 실행했다. 성공한 모델은 예상 입력·출력 쌍과 비교했다. 분할된 포트는 원래 이름 기준으로 묶었다. 모든 성공 건의 신호 쌍이 일치했다. 상수 출력의 빈 경로 집합도 포함하므로 실제 동작 검증과 구별해야 한다. 시간 파형과 수치 정확도는 검사하지 않았다.

| 대상 | 기본 미정의 | SYNTHESIS 정의 |
|---|---:|---:|
| 원본 28개 | 18 | 21 |
| 가공본 14개 | 11 | 11 |
| 전체 42개 | 29 | 32 |

시간 단위가 섞인 DragonPHY 원본 5개는 두 설정에서 모두 성공했다. inc_delay에서는 in과 inc_del이 out에 도달했다. OpenTitan의 발진기 3개는 동작 분기에서 init_start의 중복 구동으로 중단했다. 합성 분기의 성공은 상수 출력에 대한 결과다. 가공본 중 behavior는 진입 파일이 직접 SYNTHESIS를 해제한다. LPF는 Black Box를 포함한다.

| 분류 | 모델 | 기본 | SYNTHESIS | 원본 SHA-256 앞 12자리 |
|---|---|---|---|---|
| original | vsd_avsdpll | 성공 | 성공 | 86a368a54047 |
| original | vsd_avsddac | 선언 오류 | 선언 오류 | cc59c3836c45 |
| original | daq_adc_model | 성공 | 성공 | 6b259f8f8e40 |
| original | daq_dac_model | 성공 | 성공 | 8db4f0c70991 |
| original | daq_adc_dac_top | 성공 | 성공 | 1527045f5e1c |
| original | lpf | 성공 | 성공 | 128c78603def |
| original | adc_wreal | wreal | wreal | 530a0e8b4ad4 |
| original | dac6_ideal_udn | 성공 | 성공 | 67a6a25eab21 |
| original | dac6_sys_udn | 성공 | 성공 | 58bc805cfc19 |
| original | dac6_cal_udn | 성공 | 성공 | ae6b0f0beace |
| original | dragon_inc_delay | 성공 | 성공 | 11e1d5e504d6 |
| original | dragon_phase_blender | 성공 | 성공 | c95e6bb3c99e |
| original | dragon_phase_blender_1b | 성공 | 성공 | 1c3575f15fc6 |
| original | dragon_TDC_delay_unit_PR | 성공 | 성공 | 86dd9a56423d |
| original | dragon_V2T_clock_gen_S2D | 성공 | 성공 | 443814e77f56 |
| original | dragon_biasgen | 실수 구조체 | 실수 구조체 | 1ff322c7f0fd |
| original | dragon_single_to_diff_buff | 성공 | 성공 | 0d71bb1b7d85 |
| original | ot_aon_osc_original | 중복 구동 | 성공 | a438b2ed7eb9 |
| behavior | ot_aon_osc_behavior | 중복 구동 | 중복 구동 | a438b2ed7eb9 |
| original | ot_io_osc_original | 중복 구동 | 성공 | 4d5604be9b19 |
| behavior | ot_io_osc_behavior | 중복 구동 | 중복 구동 | 4d5604be9b19 |
| original | ot_sys_osc_original | 중복 구동 | 성공 | f4fb2f00b875 |
| behavior | ot_sys_osc_behavior | 중복 구동 | 중복 구동 | f4fb2f00b875 |
| original | ot_vcc_pgd_original | 성공 | 성공 | e7177170aa28 |
| behavior | ot_vcc_pgd_behavior | 성공 | 성공 | e7177170aa28 |
| original | ams_adc_model | 성공 | 성공 | 39e5b746a3d5 |
| original | ams_dac_model | 성공 | 성공 | aaf4869a25f6 |
| original | ams_ams_top | 성공 | 성공 | 1b27a9222603 |
| original | vy_comparator_circuit | 선언 오류 | 선언 오류 | f18ae70fc92b |
| original | vy_pga_circuit | 선언 오류 | 선언 오류 | e6580fe2d179 |
| original | vy_sample_hold_circuit | 선언 오류 | 선언 오류 | 3fb2d75df0e7 |
| original | vy_sar_dac_circuit | 선언 오류 | 선언 오류 | 8c689ed7fb43 |
| adapted | bits_daq_adc_model | 성공 | 성공 | 6b259f8f8e40 |
| adapted | bits_daq_dac_model | 성공 | 성공 | 8db4f0c70991 |
| adapted | bits_dac6_ideal_udn | 성공 | 성공 | 67a6a25eab21 |
| adapted | bits_ams_adc_model | 성공 | 성공 | 39e5b746a3d5 |
| adapted | bits_ams_dac_model | 성공 | 성공 | aaf4869a25f6 |
| adapted | bits_ams_ams_top | 성공 | 성공 | 1b27a9222603 |
| adapted | bits_daq_adc_dac_top | 성공 | 성공 | 1527045f5e1c |
| timescale | time_inc_delay | 성공 | 성공 | 11e1d5e504d6 |
| timescale | time_single_to_diff_buff | 성공 | 성공 | 0d71bb1b7d85 |
| timescale | time_V2T_clock_gen_S2D | 성공 | 성공 | 443814e77f56 |
