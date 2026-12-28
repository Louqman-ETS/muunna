//! Numbers of lists, pages and notes in the formats of Word.

pub fn format(n: u32, kind: &str) -> String {
    match kind {
        "lowerLetter" => letters(n, b'a'),
        "upperLetter" => letters(n, b'A'),
        "lowerRoman" => roman(n).to_lowercase(),
        "upperRoman" => roman(n),
        "decimalZero" => format!("{n:02}"),
        "ordinal" => format!("{n}."),
        "numberInDash" => format!("- {n} -"),
        "none" => String::new(),
        "arabicAbjad" | "arabicAlpha" => {
            const A: [char; 28] = [
                'أ', 'ب', 'ج', 'د', 'ه', 'و', 'ز', 'ح', 'ط', 'ي', 'ك', 'ل', 'م', 'ن', 'س', 'ع', 'ف', 'ص', 'ق', 'ر', 'ش', 'ت', 'ث', 'خ', 'ذ', 'ض', 'ظ', 'غ',
            ];
            A[(n.max(1) as usize - 1) % 28].to_string()
        }
        "chicago" => ["*", "†", "‡", "§"][(n.max(1) as usize - 1) % 4].repeat((n.max(1) as usize - 1) / 4 + 1),
        _ => n.to_string(),
    }
}

/// a, b … z, aa, bb: Word repeats the letter.
fn letters(n: u32, base: u8) -> String {
    if n == 0 {
        return String::new();
    }
    let c = (base + ((n - 1) % 26) as u8) as char;
    c.to_string().repeat(((n - 1) / 26 + 1).min(30) as usize)
}

fn roman(mut n: u32) -> String {
    if n > 3999 {
        return n.to_string();
    }
    let mut s = String::new();
    for (v, r) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats() {
        assert_eq!(super::format(4, "lowerRoman"), "iv");
        assert_eq!(super::format(28, "lowerLetter"), "bb");
        assert_eq!(super::format(7, "decimalZero"), "07");
        assert_eq!(super::format(1994, "upperRoman"), "MCMXCIV");
    }
}
