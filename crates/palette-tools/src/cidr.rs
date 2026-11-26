//! IPv4 subnets and addresses: the range a CIDR block covers, and an
//! address as a number.

use std::net::Ipv4Addr;

use crate::args::after_keyword;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Cidr;

/// An address with the length of its network prefix, `/32` when none was
/// written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    address: u32,
    prefix: u32,
    /// Whether a prefix, or a netmask, was written.
    written: bool,
}

/// The prefix length of a netmask such as `255.255.255.0`, when its ones
/// come first and without a gap.
fn prefix_of_mask(mask: Ipv4Addr) -> Option<u32> {
    let bits = u32::from(mask);
    (bits.leading_ones() + bits.trailing_zeros() == 32).then(|| bits.leading_ones())
}

impl Block {
    /// `10.0.0.0/8`, `10.0.0.1`, or `10.0.0.0 255.0.0.0`.
    fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let first = words.next()?;
        let second = words.next();
        if words.next().is_some() {
            return None;
        }
        let (address, prefix) = match (first.split_once('/'), second) {
            (Some((address, prefix)), None) => {
                // `/24` or the mask written out after the slash.
                let prefix = match prefix.parse::<Ipv4Addr>() {
                    Ok(mask) => prefix_of_mask(mask)?,
                    Err(_) => prefix.parse::<u32>().ok().filter(|prefix| *prefix <= 32)?,
                };
                (address, Some(prefix))
            }
            (None, Some(mask)) => (first, Some(prefix_of_mask(mask.parse().ok()?)?)),
            (None, None) => (first, None),
            _ => return None,
        };
        Some(Self {
            address: u32::from(address.parse::<Ipv4Addr>().ok()?),
            prefix: prefix.unwrap_or(32),
            written: prefix.is_some(),
        })
    }

    fn mask(self) -> u32 {
        u32::MAX.checked_shl(32 - self.prefix).unwrap_or(0)
    }

    fn network(self) -> u32 {
        self.address & self.mask()
    }

    fn broadcast(self) -> u32 {
        self.network() | !self.mask()
    }

    /// How many addresses a host can have in the block: the network and the
    /// broadcast address are not for hosts, except in the two blocks of
    /// `/31` and `/32`, which have no such addresses.
    fn hosts(self) -> u64 {
        let all = 1_u64 << (32 - self.prefix);
        if self.prefix >= 31 { all } else { all - 2 }
    }
}

fn dotted(bits: u32) -> String {
    Ipv4Addr::from(bits).to_string()
}

/// What an address is for, when it is for something in particular.
fn purpose(address: u32) -> &'static str {
    let ip = Ipv4Addr::from(address);
    if ip.is_loopback() {
        "Loopback"
    } else if ip.is_private() {
        "Private (RFC 1918)"
    } else if ip.is_link_local() {
        "Link-local"
    } else if ip.is_multicast() {
        "Multicast"
    } else if ip.is_unspecified() {
        "Unspecified"
    } else if ip.is_broadcast() {
        "Broadcast"
    } else {
        "Public"
    }
}

fn row(detail: &str, text: String) -> Answer {
    Answer::new(Glyph::Link, detail, text)
}

/// The rows for a block that was written with a prefix or a mask.
fn block_rows(block: Block) -> Vec<Answer> {
    let (first, last) = if block.prefix >= 31 {
        (block.network(), block.broadcast())
    } else {
        (block.network() + 1, block.broadcast() - 1)
    };
    vec![
        row(
            &format!("{} addresses", 1_u64 << (32 - block.prefix)),
            format!("{}/{}", dotted(block.network()), block.prefix),
        )
        .titled(format!(
            "{} – {}",
            dotted(block.network()),
            dotted(block.broadcast())
        )),
        row(
            &format!("{} hosts", block.hosts()),
            format!("{} - {}", dotted(first), dotted(last)),
        ),
        row("Netmask", dotted(block.mask())),
        row("Wildcard", dotted(!block.mask())),
        row("Broadcast", dotted(block.broadcast())),
    ]
}

/// The rows for an address alone: the number it is, and what it is for.
fn address_rows(address: u32) -> Vec<Answer> {
    vec![
        row(purpose(address), dotted(address)),
        row("Integer", address.to_string()),
        row("Hex", format!("0x{address:08X}")),
        row("Binary", dotted_binary(address)),
    ]
}

/// The four bytes of an address in binary, as `11000000.10101000.00000001.00000001`.
fn dotted_binary(address: u32) -> String {
    address
        .to_be_bytes()
        .iter()
        .map(|byte| format!("{byte:08b}"))
        .collect::<Vec<_>>()
        .join(".")
}

impl PaletteTool for Cidr {
    fn name(&self) -> &'static str {
        "IP and subnet"
    }

    fn about(&self) -> &'static str {
        "The range of a CIDR block, an address as a number"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Link
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("cidr", "<ip>/<prefix>", "cidr 192.168.1.0/24"),
            Usage::new("ip", "<address>", "ip 10.0.0.1"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["cidr", "subnet", "ip"]) else {
            return Vec::new();
        };
        let Some(block) = Block::parse(rest) else {
            return Vec::new();
        };
        if block.written {
            block_rows(block)
        } else {
            address_rows(block.address)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    fn texts(request: &str) -> Vec<String> {
        ask(request).into_iter().map(|answer| answer.text).collect()
    }

    #[test]
    fn a_block_is_a_range_of_addresses() {
        assert_eq!(
            texts("cidr 192.168.1.77/24"),
            [
                "192.168.1.0/24",
                "192.168.1.1 - 192.168.1.254",
                "255.255.255.0",
                "0.0.0.255",
                "192.168.1.255"
            ]
        );
        let first = &ask("cidr 10.0.0.0/8")[0];
        assert_eq!(first.title, "10.0.0.0 – 10.255.255.255");
        assert_eq!(first.detail, "16777216 addresses");
    }

    #[test]
    fn a_mask_can_be_written_instead_of_a_prefix() {
        assert_eq!(texts("cidr 10.1.2.3 255.255.0.0")[0], "10.1.0.0/16");
        assert_eq!(texts("cidr 10.1.2.3/255.255.0.0")[0], "10.1.0.0/16");
        assert!(ask("cidr 10.1.2.3 255.0.255.0").is_empty());
    }

    #[test]
    fn the_smallest_blocks_have_no_network_or_broadcast_address() {
        assert_eq!(ask("cidr 10.0.0.4/31")[1].detail, "2 hosts");
        assert_eq!(texts("cidr 10.0.0.4/32")[1], "10.0.0.4 - 10.0.0.4");
        assert_eq!(ask("cidr 10.0.0.0/30")[1].detail, "2 hosts");
        assert_eq!(texts("cidr 0.0.0.0/0")[2], "0.0.0.0");
    }

    #[test]
    fn an_address_alone_is_a_number() {
        let answers = ask("ip 192.168.1.1");
        assert_eq!(answers[0].detail, "Private (RFC 1918)");
        assert_eq!(answers[1].text, "3232235777");
        assert_eq!(answers[2].text, "0xC0A80101");
        assert_eq!(answers[3].text, "11000000.10101000.00000001.00000001");
        assert_eq!(ask("ip 8.8.8.8")[0].detail, "Public");
        assert_eq!(ask("ip 127.0.0.1")[0].detail, "Loopback");
    }

    #[test]
    fn what_is_not_an_address_asks_nothing() {
        assert!(ask("ip 999.1.1.1").is_empty());
        assert!(ask("cidr 10.0.0.0/33").is_empty());
        assert!(ask("cidr").is_empty());
        assert!(ask("ip 1.2.3").is_empty());
    }
}
