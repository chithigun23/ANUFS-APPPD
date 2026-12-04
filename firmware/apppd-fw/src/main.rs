//! ANUFS APPPD firmware: STM32F072CB hardware layer.
//!
//! No decisions are made here. Each 1 ms loop reads the four sensors and
//! VREFINT, hands the voltages to `apppd_core::monitor`, and drives the kill
//! outputs and LEDs from its report. A separate task sends the CAN frames so a
//! stuck bus can never delay the kill outputs.
#![no_std]
#![no_main]

use apppd_core::monitor::{Inputs, Monitor, Report};
use apppd_core::{cal, can_msg, config as cfg, led};
use embassy_executor::Spawner;
use embassy_stm32::adc::{self, Adc, SampleTime};
use embassy_stm32::can::{self, Can, Frame};
use embassy_stm32::gpio::{Input, Level, Output, Pull, Speed};
use embassy_stm32::peripherals::{ADC1, CAN};
use embassy_stm32::time::Hertz;
use embassy_stm32::wdg::IndependentWatchdog;
use embassy_stm32::{bind_interrupts, pac, Config};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Ticker};
use defmt_rtt as _;

/// True for the race image (`--features race`).
const RACE_BUILD: bool = cfg!(feature = "race");

#[cfg(feature = "race")]
const _: () = assert!(
    cfg::RACE_CONFIG_CONFIRMED,
    "race build refused: measure every MEASURE value in apppd-core/src/config.rs, pass RACE-SIGNOFF.md, then set RACE_CONFIG_CONFIRMED = true"
);

const BUILD: can_msg::Build = can_msg::Build {
    version: [
        parse_u8(env!("CARGO_PKG_VERSION_MAJOR")),
        parse_u8(env!("CARGO_PKG_VERSION_MINOR")),
    ],
    race: RACE_BUILD,
};

const fn parse_u8(s: &str) -> u8 {
    let b = s.as_bytes();
    let mut v: u8 = 0;
    let mut i = 0;
    while i < b.len() {
        v = v * 10 + (b[i] - b'0');
        i += 1;
    }
    v
}

bind_interrupts!(struct Irqs {
    ADC1_COMP => adc::InterruptHandler<ADC1>;
    CEC_CAN => can::TxInterruptHandler<CAN>,
               can::Rx0InterruptHandler<CAN>,
               can::Rx1InterruptHandler<CAN>,
               can::SceInterruptHandler<CAN>;
});

/// Factory VREFINT calibration value, measured at VDDA = 3.3 V
/// (STM32F072 datasheet, embedded reference voltage).
const VREFINT_CAL_ADDR: usize = 0x1FFF_F7BA;

/// ADC sample time. With the default 14 MHz HSI14 ADC clock this is about
/// 5 us, above the 4 us VREFINT minimum. The sensor channels are driven by
/// the TLV9062 buffers through 150 ohm, so they settle well within it.
const SAMPLE_TIME: SampleTime = SampleTime::CYCLES71_5;

#[derive(Clone, Copy)]
struct Snapshot {
    report: Report,
    sensor_mv: [u32; 4],
    vdda_mv: u32,
    can_fault_pin: bool,
    watchdog_reset: bool,
}

static CAN_OUT: Signal<CriticalSectionRawMutex, Snapshot> = Signal::new();

/// Runs before any clock setup, so a dead crystal (embassy waits for HSE
/// with no timeout) can neither leave the ETB powered nor hang forever:
/// PB10 goes high (ETB kill) and the IWDG starts with its reset-default
/// prescaler and reload (about 0.4 s). `IndependentWatchdog::new` later sets
/// the real timeout. `embassy_stm32::init` only enables GPIO clocks, it does
/// not reset the ports, so PB10 stays high through it.
fn early_fail_safe() {
    force_etb_kill();
    pac::IWDG.kr().write(|w| w.set_key(pac::iwdg::vals::Key::START));
}

/// Drive PB10 high (ETB kill) straight through the registers. Safe to call
/// from any context, including fault handlers and before `init`.
fn force_etb_kill() {
    use pac::gpio::vals::Moder;
    pac::RCC.ahbenr().modify(|w| w.set_gpioben(true));
    let _ = pac::RCC.ahbenr().read(); // let the clock come up before touching GPIOB
    pac::GPIOB.bsrr().write(|w| w.set_bs(10, true));
    pac::GPIOB.moder().modify(|w| w.set_moder(10, Moder::OUTPUT));
}

/// Fail-safe stop: ETB kill on, then spin until the watchdog resets the chip
/// (at most `WATCHDOG_TIMEOUT_US`). The reset then starts in `EtbCut` with the
/// usual 1 s close-or-ignition-kill rule.
fn fail_safe_halt() -> ! {
    cortex_m::interrupt::disable();
    force_etb_kill();
    loop {
        cortex_m::asm::nop();
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    use core::sync::atomic::{AtomicBool, Ordering};
    static PANICKED: AtomicBool = AtomicBool::new(false);
    // Kill first, log second: logging can itself fail.
    cortex_m::interrupt::disable();
    force_etb_kill();
    if !PANICKED.load(Ordering::Relaxed) {
        PANICKED.store(true, Ordering::Relaxed);
        defmt::error!("panic: {}", defmt::Display2Format(info));
    }
    fail_safe_halt()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
    fail_safe_halt()
}

/// Any interrupt without a handler.
#[cortex_m_rt::exception]
unsafe fn DefaultHandler(_irqn: i16) -> ! {
    fail_safe_halt()
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    early_fail_safe();

    // Read the reset cause before anything can clear it. Every reset on the
    // F0 also sets PINRSTF, so it is not used.
    let csr = pac::RCC.csr().read();
    let watchdog_reset = csr.iwdgrstf() || csr.wwdgrstf();
    let abnormal_reset = watchdog_reset || csr.sftrstf() || csr.lpwrrstf();
    pac::RCC.csr().modify(|w| w.set_rmvf(true));

    let mut config = Config::default();
    {
        use embassy_stm32::rcc::*;
        // 24 MHz crystal Y1 -> PLL x2 -> 48 MHz SYSCLK, AHB and APB at 48 MHz.
        config.rcc.hse = Some(Hse { freq: Hertz(24_000_000), mode: HseMode::Oscillator });
        config.rcc.pll = Some(Pll { src: PllSource::HSE, prediv: PllPreDiv::DIV1, mul: PllMul::MUL2 });
        config.rcc.sys = Sysclk::PLL1_P;
        config.rcc.ahb_pre = AHBPrescaler::DIV1;
        config.rcc.apb1_pre = APBPrescaler::DIV1;
    }
    let p = embassy_stm32::init(config);

    // Kill outputs. Init and the abnormal-reset start state both have the ETB
    // kill on and the ignition kill off. High on PB10/PB11 turns Q2/Q1 on and
    // pulls ETB_IN/IGN_IN to GND.
    let mut etb_kill = Output::new(p.PB10, Level::High, Speed::Low);
    let mut ign_kill = Output::new(p.PB11, Level::Low, Speed::Low);

    // LED1 is common-anode to +3V3, so the channels are active low. Start off.
    let mut led1 = Output::new(p.PB12, Level::High, Speed::Low);
    let mut led2 = Output::new(p.PB13, Level::High, Speed::Low);

    // TCAN337 S pin low = normal mode (high = silent).
    let _can_silent = Output::new(p.PB1, Level::Low, Speed::Low);
    let can_fault = Input::new(p.PB0, Pull::Up);

    if abnormal_reset {
        defmt::warn!("abnormal reset (watchdog={}), starting with ETB cut", watchdog_reset);
    }

    let mut wdg = IndependentWatchdog::new(p.IWDG, cfg::WATCHDOG_TIMEOUT_US);
    wdg.unleash();

    let mut adc = Adc::new(p.ADC1, Irqs);
    let mut vref = adc.enable_vref();
    // SAFETY: fixed, always-readable address in the system memory area.
    let vrefint_cal = unsafe { core::ptr::read_volatile(VREFINT_CAL_ADDR as *const u16) };
    let (mut apps1, mut apps2, mut tps1, mut tps2) = (p.PA0, p.PA1, p.PA2, p.PA3);

    let can = Can::new(p.CAN, p.PB8, p.PB9, Irqs);
    spawner.spawn(can_task(can).unwrap());

    let mut monitor = Monitor::new(cfg::PARAMS, abnormal_reset);
    let mut ticker = Ticker::every(Duration::from_millis(cfg::LOOP_PERIOD_MS));
    let mut last_ms = Instant::now().as_millis();
    let mut next_can_ms = last_ms;
    let mut next_log_ms = last_ms;

    defmt::info!(
        "APPPD firmware {}.{} race={} started, VREFINT_CAL={}",
        BUILD.version[0],
        BUILD.version[1],
        BUILD.race,
        vrefint_cal
    );

    loop {
        ticker.next().await;
        let now_ms = Instant::now().as_millis();
        let dt_ms = (now_ms - last_ms) as u32;
        last_ms = now_ms;

        let vref_raw = adc.read(&mut vref, SAMPLE_TIME).await;
        let raw = [
            adc.read(&mut apps1, SAMPLE_TIME).await,
            adc.read(&mut apps2, SAMPLE_TIME).await,
            adc.read(&mut tps1, SAMPLE_TIME).await,
            adc.read(&mut tps2, SAMPLE_TIME).await,
        ];

        let vdda = cal::vdda_mv(vref_raw, vrefint_cal);
        let vdda_mv = vdda.unwrap_or(0);
        let mv = raw.map(|r| cal::sensor_mv(r, vdda_mv));
        let inputs = Inputs {
            apps1_mv: mv[0],
            apps2_mv: mv[1],
            tps1_mv: mv[2],
            tps2_mv: mv[3],
            vdda_ok: cal::vdda_ok(vdda),
        };

        let r = monitor.step(&inputs, dt_ms);

        etb_kill.set_level(Level::from(r.etb_cut));
        ign_kill.set_level(Level::from(r.ign_cut));

        let (l1, l2) = led::pattern(r.state, now_ms);
        led1.set_level(Level::from(!l1));
        led2.set_level(Level::from(!l2));

        if now_ms >= next_can_ms {
            next_can_ms = now_ms + cfg::CAN_STATUS_PERIOD_MS;
            CAN_OUT.signal(Snapshot {
                report: r,
                sensor_mv: mv,
                vdda_mv,
                can_fault_pin: can_fault.is_high(),
                watchdog_reset,
            });
        }

        if now_ms >= next_log_ms {
            next_log_ms = now_ms + 500;
            defmt::info!(
                "state={} pedal={} thr={} active={:#06x} tripped={:#06x} mV={} vdda={}",
                r.state as u8,
                r.pedal,
                r.throttle,
                r.active,
                r.tripped,
                mv,
                vdda_mv
            );
        }

        wdg.pet();
    }
}

#[embassy_executor::task]
async fn can_task(mut can: Can<'static>) {
    can.set_bitrate(cfg::CAN_BITRATE);
    can.enable().await;
    defmt::info!("CAN enabled at {} bit/s", cfg::CAN_BITRATE);

    let raw_every = (cfg::CAN_RAW_PERIOD_MS / cfg::CAN_STATUS_PERIOD_MS).max(1) as u8;
    let mut counter: u8 = 0;
    loop {
        let s = CAN_OUT.wait().await;
        send(&mut can, can_msg::STATUS_OFFSET, &can_msg::status(&s.report));
        send(
            &mut can,
            can_msg::STATE_OFFSET,
            &can_msg::state(&s.report, counter, s.can_fault_pin, s.watchdog_reset, s.vdda_mv, BUILD),
        );
        if counter % raw_every == 0 {
            send(&mut can, can_msg::RAW_OFFSET, &can_msg::raw(s.sensor_mv));
        }
        counter = counter.wrapping_add(1);
    }
}

/// Queue a frame without waiting. If all mailboxes are busy (no other node
/// acknowledging, bus off) the frame is dropped.
fn send(can: &mut Can<'static>, offset: u16, data: &[u8; 8]) {
    if let Ok(frame) = Frame::new_standard(cfg::CAN_BASE_ID + offset, data) {
        let _ = can.try_write(&frame);
    }
}
