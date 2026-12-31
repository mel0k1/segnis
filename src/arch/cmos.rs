use core::hint::spin_loop;

const ADDRESS_PORT: u16 = 0x70;
const DATA_PORT: u16 = 0x71;

const REG_SECONDS: u8 = 0x00;
const REG_MINUTES: u8 = 0x02;
const REG_HOURS: u8 = 0x04;
const REG_DAY: u8 = 0x07;
const REG_MONTH: u8 = 0x08;
const REG_YEAR: u8 = 0x09;
const REG_CENTURY: u8 = 0x32;
const REG_STATUS_A: u8 = 0x0A;
const REG_STATUS_B: u8 = 0x0B;

fn read_reg(register: u8) -> u8 {
    unsafe {
        x86_64::instructions::port::Port::new(ADDRESS_PORT).write(register & 0x7F);
        x86_64::instructions::port::Port::new(DATA_PORT).read()
    }
}

fn bcd(value: u8) -> u8 {
    (value >> 4) * 10 + (value & 0x0F)
}

fn update_in_progress() -> bool {
    read_reg(REG_STATUS_A) & 0x80 != 0
}

fn read_time() -> (u64, u64, u64, u64, u64, u64, u64) {
    loop {
        if !update_in_progress() {
            let (mut second, mut minute, mut hour, mut day, mut month, mut year, mut century) = (
                read_reg(REG_SECONDS),
                read_reg(REG_MINUTES),
                read_reg(REG_HOURS),
                read_reg(REG_DAY),
                read_reg(REG_MONTH),
                read_reg(REG_YEAR),
                read_reg(REG_CENTURY),
            );
            if update_in_progress() {
                spin_loop();
                continue;
            }
            let binary = read_reg(REG_STATUS_B) & 0x04 != 0;
            if !binary {
                second = bcd(second);
                minute = bcd(minute);
                hour = bcd(hour & 0x7F);
                day = bcd(day);
                month = bcd(month);
                year = bcd(year);
                century = bcd(century);
            }
            let hour_12 = read_reg(REG_STATUS_B) & 0x02 == 0;
            if hour_12 {
                let pm = read_reg(REG_HOURS) & 0x80 != 0;
                if pm && hour < 12 {
                    hour += 12;
                }
                if !pm && hour == 12 {
                    hour = 0;
                }
            }
            if century == 0 {
                century = 20;
            }
            return (
                second as u64,
                minute as u64,
                hour as u64,
                day as u64,
                month as u64,
                year as u64,
                century as u64,
            );
        }
        spin_loop();
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

pub fn epoch_seconds() -> i64 {
    let (second, minute, hour, day, month, year, century) = read_time();
    let full_year = century * 100 + year;
    let days = days_from_civil(full_year as i64, month as i64, day as i64);
    days * 86_400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64
}
