/// Ultra-lightweight zero-allocation bilingual helper (English default + Turkish).
#[inline]
pub fn t<'a>(is_tr: bool, en: &'a str, tr_text: &'a str) -> &'a str {
    if is_tr {
        tr_text
    } else {
        en
    }
}

pub fn month_name(is_tr: bool, m: u32) -> &'static str {
    if is_tr {
        match m {
            1 => "Ocak",
            2 => "Şubat",
            3 => "Mart",
            4 => "Nisan",
            5 => "Mayıs",
            6 => "Haziran",
            7 => "Temmuz",
            8 => "Ağustos",
            9 => "Eylül",
            10 => "Ekim",
            11 => "Kasım",
            12 => "Aralık",
            _ => "",
        }
    } else {
        match m {
            1 => "January",
            2 => "February",
            3 => "March",
            4 => "April",
            5 => "May",
            6 => "June",
            7 => "July",
            8 => "August",
            9 => "September",
            10 => "October",
            11 => "November",
            12 => "December",
            _ => "",
        }
    }
}

pub fn weekday_name(is_tr: bool, wd_mon0: u32) -> &'static str {
    if is_tr {
        match wd_mon0 {
            0 => "Pazartesi",
            1 => "Salı",
            2 => "Çarşamba",
            3 => "Perşembe",
            4 => "Cuma",
            5 => "Cumartesi",
            _ => "Pazar",
        }
    } else {
        match wd_mon0 {
            0 => "Monday",
            1 => "Tuesday",
            2 => "Wednesday",
            3 => "Thursday",
            4 => "Friday",
            5 => "Saturday",
            _ => "Sunday",
        }
    }
}

pub fn weekday_short_headers(is_tr: bool) -> [&'static str; 7] {
    if is_tr {
        ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"]
    } else {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    }
}
