# SiliconWorks Linux 이식 조사

2026-12-15 조사 기록 · SiliconWorks 0.8.0 · HEAD `bfa809f` 이후 미커밋 변경을 포함한 작업 트리 기준

**상태는 사전 조사 단계다.** Windows에서 소스와 패키지 배포 정보를 확인했다. Linux 빌드, 설치, GUI 실행, RTL·RDL Import는 아직 검증하지 않았다. 조사 당시 개발 PC에는 WSL이 설치되어 있지 않았다.

## 다시 시작할 때

먼저 목표 배포판과 가장 오래된 지원 버전, CPU 아키텍처, GUI 접속 방식, 인터넷 및 관리자 권한 유무를 확인한다. 회사 설계 서버, Rocky Linux/RHEL, 오프라인 배포는 후보이며 확정된 요구사항은 아니다.

하나의 Rust 소스 트리에서 Windows와 Linux를 빌드하는 방향을 권장한다. 첫 검증 대상으로 Linux x86-64, Python 3.12, OpenGL을 제안한다. Windows에서 개발할 경우 [WSL2와 WSLg](https://learn.microsoft.com/en-us/windows/wsl/tutorials/gui-apps)로 먼저 실행하고, 최종 검증은 실제 사용 환경에서 수행한다.

## 소스 점검 결과

| 영역 | 조사 당시 상태와 이식 작업 |
|---|---|
| GUI | [Cargo.toml](../Cargo.toml)에서 eframe 0.31.1의 기본 기능을 끄고 있다. Linux 빌드에 [x11과 wayland 기능](https://docs.rs/crate/eframe/0.31.1/features)을 명시하고 Cargo.lock 변경을 확인한다. 기본 OpenGL 경로부터 검증한다. |
| 소프트웨어 렌더링 | [main.rs](../src/main.rs)의 software 기능은 DX12 WARP 전용이다. Windows 빌드로 한정하고 Linux에서는 Mesa 환경의 `LIBGL_ALWAYS_SOFTWARE=1 ./siliconworks`를 시험한다. VNC와 SSH X11 환경에서도 확대·이동과 큰 도면의 반응성을 확인한다. |
| 파일 및 확인 창 | [rfd 0.15.4](https://docs.rs/rfd/0.15.4/rfd/)의 기본 Linux 백엔드는 XDG Desktop Portal이다. 최소 구성 서버에서는 세션 D-Bus, 포털 백엔드와 Zenity 가용성을 확인한다. 파일 선택, 저장 취소, 미저장 변경 폐기 확인을 각각 시험한다. |
| 설정·도구 경로 | [theme.rs](../src/theme.rs), [slang.rs](../src/rtl/slang.rs), [yosys.rs](../src/rtl/yosys.rs), [rdl.rs](../src/rdl.rs)에 Windows 경로가 있다. OS별 경로 결정을 공통 모듈로 분리한다. |
| 분석 취소 | [progress.rs](../src/rtl/progress.rs)의 Windows용 프로세스 트리 종료와 Python 테스트 경로를 점검한다. Linux에서 대형 Import를 취소한 뒤 자식 프로세스가 남지 않는지 확인한다. |
| 저장·외부 수정 | [disk.rs](../src/disk.rs)에 비Windows 저장 경로가 있다. 외부 LLM의 연속 수정, 저장 충돌, 임시 파일 교체를 로컬 디스크와 실제 공유 파일시스템에서 검증한다. |
| 프로젝트 호환성 | [rdl.rs](../src/rdl.rs)의 상대경로와 [Import 비교](../src/editor/import_review.rs)의 원본 식별 키를 점검한다. 프로젝트 내부 경로는 상대경로와 `/`로 통일하고 과거 Windows 구분자와 파일명 대소문자 차이를 시험한다. 경로 표기만 바뀌어도 `rtlReview` 기록이 끊기지 않아야 한다. |

[XDG 표준](https://specifications.freedesktop.org/basedir/latest/)의 환경변수를 우선 사용하고, 미지정 시 설정은 `~/.config/siliconworks/`, 도구는 `~/.local/share/siliconworks/tools/`, 캐시는 `~/.cache/siliconworks/`를 사용하는 안이다. 프로젝트 안에 실행 환경을 저장할 필요는 없다.

## 분석 도구 호환성

| 도구 | 조사 당시 버전 | 확인한 배포 파일 |
|---|---|---|
| [pyslang](https://pypi.org/project/pyslang/12.2.0/) | 12.2.0 | cp311-abi3, manylinux 2.27/2.28 x86-64 |
| [yowasp-yosys](https://pypi.org/project/yowasp-yosys/0.71.0.0.post1285/) | 0.71.0.0.post1285 | py3-none-any. 하위 의존성인 Wasmtime 47.0.1의 Linux x86-64 배포 파일도 확인했다. |
| [systemrdl-compiler](https://pypi.org/project/systemrdl-compiler/1.33.0/) | 1.33.0 | cp37-abi3, manylinux 2.17 x86-64 |

Windows에서 Linux x86-64용 플랫폼 태그를 지정한 pip 설치 시뮬레이션이 성공했다. 대상 Linux의 glibc, Python 환경과 실제 실행 호환성은 별도로 확인해야 한다. 특히 glibc 2.27 미만 환경은 위 pyslang 바이너리의 지원 범위를 벗어난다.

다음은 대상 Linux의 Python 3.12 환경에서 다시 확인할 명령이다.

```bash
python3.12 -m pip install --dry-run --ignore-installed --only-binary=:all: \
  pyslang==12.2.0 yowasp-yosys==0.71.0.0.post1285 systemrdl-compiler==1.33.0
```

설치 후에는 [Windows 설치 스크립트](../scripts/install-rtl.ps1)와 같은 기준으로 `yowasp-yosys -Q -p 'help read_slang'`에서 `--keep-hierarchy`를 확인하고 실제 SystemVerilog 예제를 Import한다. 시스템의 다른 Yosys가 먼저 선택되지 않도록 아래 기존 환경변수로 설치 위치를 지정할 수 있다.

| 환경변수 | Linux 가상환경 기준 경로 예시 |
|---|---|
| `SILICONWORKS_SLANG_PYTHON` | `tools/slang/bin/python` |
| `SILICONWORKS_YOSYS` | `tools/slang/bin/yowasp-yosys` |
| `SILICONWORKS_RDL_PYTHON` | `tools/rdl/bin/python` |

## 구현·검증 순서

- [ ] 목표 환경과 최소 지원 버전을 정하고 Linux 네이티브 Rust 빌드를 구성한다.
- [ ] X11과 Wayland에서 Diagram, Registers, Trace, D2Coding 한글 입력, 파일 대화상자와 설정 복원을 확인한다.
- [ ] 분석 엔진을 설치하지 않은 상태에서 저장된 UART16550 프로젝트를 열고 CLI의 `validate`, `inspect`, `connections`, `trace`와 GUI 결과를 비교한다.
- [ ] RTL·RDL 도구를 설치하고 UART16550의 RTL Top과 RDL을 새로 Import한다. 혼합 회로, Attribute, 비트 범위, FF 데이터·제어, 영구 ID 이름 변경도 검사한다.
- [ ] Windows → Linux → Windows 순서로 저장·재열기·재Import한다. 노트, HSR, 배치, 그룹 ID, RDL 참조, 기존 비교 결정과 Trace가 유지되는지 확인한다.
- [ ] 대상 OS에서 기존 테스트를 실행하고 실제 통과·실패·건너뜀을 기록한다. 조사 직전 Windows에서는 127개 통과, OpenC906 관련 3개 제외였다. 대규모 회귀 기준은 [RTL 엔진 문서](RTL_ENGINE.md)를 참고한다.
- [ ] 실제 원격 서버에서 GPU 부재, Import 취소, 대규모 설계 저장 시간과 메모리 사용량을 측정한다.
- [ ] 깨끗한 사용자 계정에서 설치·실행·업데이트를 검증한다. 오프라인 요구가 있으면 네트워크를 차단한 상태에서도 시험한다.

## 배포 후보

초기에는 네이티브 실행파일과 설치 스크립트로 시작한다. 제한된 서버에서는 실행파일, Python 런타임, 하위 의존성을 포함한 wheel 묶음, 실행 스크립트와 라이선스를 담은 `.tar.gz`를 우선 검토한다. 사용자 전용 경로에서 가상환경을 구성하고 시스템 Python과 EDA 환경은 유지한다.

단일 실행파일이 필요하면 [AppImage 배포 권장사항](https://docs.appimage.org/reference/best-practices.html)에 따라 지원 대상 중 가장 오래된 기반 환경에서 빌드한다. 배포판이 확정되면 deb 또는 rpm도 검토할 수 있다. 자동 빌드와 릴리스는 실제 Linux 검증 이후 결정한다.
