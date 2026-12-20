#!/usr/bin/env perl
# Issue #34. What NetBird says about one host, with placeholders for names and addresses. Throwaway.
# Usage: spike/sandbox-check/netbird-watch.pl example <host name or NetBird IP>
#        spike/sandbox-check/netbird-watch.pl watch <host name or NetBird IP> <port that answers>
# `example` prints its part of `netbird status --json` once. `watch` prints a line at each change, and
# how long NetBird shows the host as connected after its last answer. Stop it with Ctrl+C.
use strict;
use warnings;
use Errno qw(ECONNREFUSED);
use IO::Socket::INET;
use JSON::PP;
use POSIX qw(strftime);
use Time::Local qw(timegm);

$| = 1;
my ($mode, $name, $port) = @ARGV;
my $netbird = $ENV{NETBIRD} || 'netbird';
my $ok = defined $name && ($mode eq 'example' ? @ARGV == 2 : $mode eq 'watch' && @ARGV == 3);
die "Usage: $0 example <host> | watch <host> <port>\n" unless $ok;

# The host's part of the status, or undef with the reason.
sub peer {
    my $text = '';
    my $pid = open my $out, '-|', $netbird, 'status', '--json' or return undef, "cannot run $netbird";
    my $done = eval {
        local $SIG{ALRM} = sub { die "time\n" };
        alarm 10;
        local $/;
        $text = <$out> // '';
        alarm 0;
        1;
    };
    kill 'KILL', $pid unless $done;
    close $out;
    return undef, 'netbird status hung' unless $done;
    my $all = eval { decode_json($text) } or return undef, 'no JSON from netbird status';
    for my $p (@{ $all->{peers}{details} || [] }) {
        my $host = lc($p->{fqdn} // '');
        return $p if $host eq lc $name || index($host, lc "$name.") == 0 || ($p->{netbirdIp} // '') eq $name;
    }
    return undef, 'host not listed; NetBird says ' . ($all->{daemonStatus} // 'nothing');
}

# The kind of an address, with its port: never the address itself.
sub kind {
    my ($address) = @_;
    return $address // '' unless ($address // '') =~ /^\[?(.+?)\]?:(\d+)$/;
    my ($ip, $p) = ($1, $2);
    return 'IPV6' . ($ip =~ /^fe80/i ? '_LINK_LOCAL' : $ip =~ /^f[cd]/i ? '_PRIVATE' : '') . ":$p" if $ip =~ /:/;
    my ($a, $b) = split /\./, $ip;
    return "PRIVATE_IPV4:$p" if $a == 10 || ($a == 172 && $b >= 16 && $b < 32) || ($a == 192 && $b == 168);
    return "CGNAT_OR_MESH_IPV4:$p" if $a == 100 && $b >= 64 && $b < 128;
    return "PUBLIC_IPV4:$p";
}

sub endpoints { my ($p) = @_; map { kind($p->{iceCandidateEndpoint}{$_}) } qw(local remote) }

# Seconds since a time such as 2026-12-20T09:06:07.123+01:00. Undef = never.
sub age {
    my ($text) = @_;
    my ($y, $mo, $d, $h, $mi, $s, $sign, $zh, $zm) =
        ($text // '') =~ /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)(?:\.\d+)?(?:Z|([+-])(\d\d):(\d\d))$/ or return;
    return if $y < 2000;
    my $offset = $sign ? "${sign}1" * ($zh * 3600 + $zm * 60) : 0;
    return time - (timegm($s, $mi, $h, $d, $mo - 1, $y) - $offset);
}

# A refused connection counts: something answered.
sub answers {
    my ($ip) = @_;
    return 1 if IO::Socket::INET->new(PeerAddr => $ip, PeerPort => $port, Proto => 'tcp', Timeout => 2);
    return $! == ECONNREFUSED;
}

if ($mode eq 'example') {
    my ($p, $why) = peer();
    die "$why\n" unless $p;
    my ($local, $remote) = endpoints($p);
    my %shown = (%$p, fqdn => 'HOST.DOMAIN', netbirdIp => 'HOST_IP', publicKey => 'KEY',
        iceCandidateEndpoint => { local => $local, remote => $remote });
    $shown{netbirdIpv6} = 'HOST_IPV6' if $shown{netbirdIpv6};
    $shown{relayAddress} = 'RELAY' if $shown{relayAddress};
    $shown{networks} = ['NETWORK'] if @{ $shown{networks} || [] };
    # A field that this script does not know could hold a name or an address.
    my %known = map { $_ => 1 } qw(fqdn netbirdIp netbirdIpv6 publicKey status lastStatusUpdate connectionType
        iceCandidateType iceCandidateEndpoint relayAddress lastWireguardHandshake transferReceived transferSent
        latency quantumResistance networks);
    $shown{$_} = 'NOT SHOWN' for grep { !$known{$_} } keys %shown;
    print JSON::PP->new->pretty->canonical->encode(\%shown);
    exit;
}

my ($last, $printed, $answered, $was_connected) = ('', 0, undef, 0);
while (1) {
    my ($p, $why) = peer();
    my ($state, $extra) = ($why, '');
    if ($p) {
        my $answers = answers($p->{netbirdIp});
        $answered = time if $answers;
        $state = join ', ', $p->{status}, $p->{connectionType}, 'ICE ' . join('/', endpoints($p)),
            $answers ? 'answers' : 'NO ANSWER';
        my $age = age($p->{lastWireguardHandshake});
        $extra = defined $age ? "; last handshake ${age} s ago" : '; no handshake';
        my $connected = $p->{status} eq 'Connected';
        if ($was_connected && !$connected) {
            $extra .= defined $answered
                ? '; was shown as connected for ' . (time - $answered) . ' s after the last answer'
                : '; never answered on this port';
        }
        $was_connected = $connected;
    }
    if ($state ne $last || time - $printed >= 30) {
        print strftime('%H:%M:%S', localtime), " $state$extra\n";
        ($last, $printed) = ($state, time);
    }
    sleep 2;
}
