#!/bin/sh
# Builds the Maildir stores of the step 5a parity cases.
S=/tmp/claude-1000/s/000664943403/scratchpad/step5a
M=$S/mail
chmod -R u+rwx $M 2>/dev/null
rm -rf $M
for d in plain plain/Sent plain/Empty pp pp/.Sent many; do
  mkdir -p $M/$d/cur $M/$d/new $M/$d/tmp
done

P=$M/plain
printf 'Message-ID: <m1@example.org>\r\nFrom: Alice <alice@example.org>\r\nTo: Bob <bob@example.org>\r\nSubject: Plain hello\r\nDate: Tue, 10 Nov 2026 09:00:00 +0100\r\n\r\nHi\r\n' >$P/cur/1700000001.M1P1.host:2,S
printf 'Message-ID: <m2@example.org>\r\nIn-Reply-To: <m1@example.org>\r\n <m0@example.org>\r\nFrom: =?UTF-8?Q?Ren=C3=A9?= <rene@example.org>, carol@example.org\r\nTo: alice@example.org\r\nSubject: =?UTF-8?Q?caf=C3?=\r\n =?UTF-8?Q?=A9_cr=C3=A8me?=\r\nDate: Wed, 11 Nov 2026 10:30:00 +0000\r\n\r\nBody\r\n' >$P/cur/1700000002.M2P1.host:2,RS
printf 'From: dave@example.org\r\nSubject: Caf\351 latin\r\nDate: Thu, 12 Nov 2026 23:15:00 -0500\r\n\r\nraw latin\r\n' >$P/new/1700000003.M3P1.host
printf 'From: Eve <eve@example.org>\r\nTo: bob@example.org\r\nSubject: Report attached\r\nDate: Fri, 13 Nov 2026 08:00:00 +0200\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary="b"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n--b\r\nContent-Type: application/pdf; name="r.pdf"\r\nContent-Disposition: attachment; filename="r.pdf"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--b--\r\n' >$P/cur/1700000004.M4P1.host:2,FS
printf 'From: Frank <frank@example.org>\r\nSubject: No date here\r\n\r\nundated\r\n' >$P/cur/1700000005.M5P1.host:2,
printf 'just a body with no header\r\n' >$P/cur/1700000006.M6P1.host:2,S
printf 'Subject: locked\r\n\r\nx\r\n' >$P/cur/1700000007.M7P1.host:2,S
chmod 000 $P/cur/1700000007.M7P1.host:2,S
printf 'From: Grace <grace@example.org>\r\nSubject: Wrong weekday\r\n\tfolded with a tab\r\nDate: Mon, 14 Nov 2026 12:00:00 +0000\r\nX-Note: x\r\n\r\nx\r\n' >$P/cur/1700000008.M8P1.host:2,DPT
printf 'From: Heidi <heidi@example.org>\r\nSubject: Inline image only\r\nDate: Sun, 15 Nov 2026 07:00:00 +0000\r\nContent-Type: multipart/related; boundary="b"\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<img src="cid:i">\r\n--b\r\nContent-Type: image/png\r\nContent-ID: <i>\r\n\r\nPNG\r\n--b--\r\n' >$P/cur/1700000009.M9P1.host:2,S
printf 'From: Ivan <ivan@example.org>\r\nSubject: Same date A\r\nDate: Tue, 10 Nov 2026 09:00:00 +0100\r\n\r\nx\r\n' >$P/cur/1700000010.M10P1.host:2,S
printf 'From: =?ISO-8859-1?Q?J=F6rg?= <jorg@example.org>\r\nSubject: =?ISO-8859-1?B?SuRnZXI=?= and =?UTF-8?B?8J+Ygg==?=\r\nDate: 16 Nov 2026 06:00:00 +0100\r\n\r\nx\r\n' >$P/cur/1700000011.M11P1.host:2,S
printf 'From: Esc <esc@example.org>\r\nSubject: Hi\033[2J there\r\nDate: Tue, 17 Nov 2026 06:00:00 +0000\r\n\r\nx\r\n' >$P/cur/1700000012.M12P1.host:2,S

printf 'From: Me <me@example.org>\r\nTo: Bob <bob@example.org>, carol@example.org\r\nSubject: Sent one\r\nDate: Tue, 10 Nov 2026 09:00:00 +0100\r\n\r\nx\r\n' >$P/Sent/cur/1700000101.M1P1.host:2,S
printf 'From: Me <me@example.org>\r\nSubject: Sent without recipient\r\nDate: Tue, 10 Nov 2026 10:00:00 +0100\r\n\r\nx\r\n' >$P/Sent/cur/1700000102.M2P1.host:2,S

printf 'From: pp@example.org\r\nSubject: pp inbox\r\nDate: Tue, 10 Nov 2026 09:00:00 +0100\r\n\r\nx\r\n' >$M/pp/cur/1700000201.M1P1.host:2,S
printf 'From: pp@example.org\r\nSubject: pp sent\r\nDate: Tue, 10 Nov 2026 09:00:00 +0100\r\n\r\nx\r\n' >$M/pp/.Sent/cur/1700000202.M1P1.host:2,S

i=1
while [ $i -le 70 ]; do
  d=$(( (i % 28) + 1 ))
  printf 'From: n%s@example.org\r\nSubject: number %s\r\nDate: %s Oct 2026 10:00:00 +0000\r\n\r\nx\r\n' $i $i $d >$M/many/cur/17000003$(printf %02d $i).M1P1.host:2,S
  i=$((i + 1))
done

K=$M/keywords
mkdir -p $K/cur $K/new $K/tmp
printf '0 Work\n1 $Junk\n' >$K/dovecot-keywords
printf 'From: kw@example.org\r\nSubject: keywords\r\nDate: Tue, 10 Nov 2026 09:00:00 +0100\r\n\r\nx\r\n' >$K/cur/1700000401.M1P1.host:2,Sab

E=$M/plain/Edge
mkdir -p $E/cur $E/new $E/tmp
printf 'From: a@example.org\r\nSubject: =?utf-8?Q?under_score?= =?x-unknown?Q?abc?= tail\r\nDate: Tue, 10 Nov 2026 01:00:00 +0000\r\n\r\nx\r\n' >$E/cur/1.e:2,S
printf 'From: a@example.org\r\nSubject: =?utf-8*fr?Q?langue_fr?=\r\nDate: Tue, 10 Nov 2026 02:00:00 +0000\r\n\r\nx\r\n' >$E/cur/2.e:2,S
printf 'From: a@example.org\r\nSubject:   \r\nTo: Team: b@example.org, "C, D" <c@example.org>;, undisclosed-recipients:;\r\nDate: Tue, 10 Nov 2026 03:00:00 +0000\r\n\r\nx\r\n' >$E/cur/3.e:2,S
printf 'From: a@example.org\r\nSubject: =?utf-8?B?w6k?= broken =?utf-8?Q?a b?=\r\nDate: Tue, 10 Nov 2026 04:00:00 +0000\r\n\r\nx\r\n' >$E/cur/4.e:2,S
printf 'From: a@example.org\r\nSubject: two\r\n   folds\r\n\there\r\nDate: Tue, 10 Nov 2026 05:00:00 +0000\r\nMessage-ID: <  spaced@example.org >\r\nIn-Reply-To: bare@example.org other@example.org\r\n\r\nx\r\n' >$E/cur/5.e:2,S
printf 'From: a@example.org\r\nSubject: =?iso-8859-1?q?=E9t=E9?==?iso-8859-1?q?_chaud?=\r\nDate: Tue, 10 Nov 2026 06:00:00 +0000\r\nContent-Type: multipart/signed; boundary="b"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: application/pgp-signature\r\nContent-Disposition: attachment\r\n\r\nsig\r\n--b--\r\n' >$E/cur/6.e:2,S
printf 'From: a@example.org\r\nSubject: digest\r\nDate: Tue, 10 Nov 2026 07:00:00 +0000\r\nContent-Type: multipart/digest; boundary="b"\r\n\r\n--b\r\n\r\nFrom: x@example.org\r\n\r\ninner\r\n--b--\r\n' >$E/cur/7.e:2,S
printf 'From: a@example.org\r\nSubject: bad type\r\nDate: Tue, 10 Nov 2026 08:00:00 +0000\r\nContent-Type: multipart/mixed; boundary="b"\r\n\r\n--b\r\nContent-Type: application/x foo\r\n\r\nzz\r\n--b\r\nContent-Type: image/png\r\nContent-ID: <>\r\n\r\nPNG\r\n--b--\r\n' >$E/cur/8.e:2,S
printf 'From: a@example.org\r\nSubject: =?utf-8?Q?a=4?= cost \200 5\r\nDate: Tue, 10 Nov 2026 09:00:00 +0000\r\n\r\nx\r\n' >$E/cur/9.e:2,S
