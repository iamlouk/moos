-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipv6withipv4A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://\[2001:db8:85a3::8a2e:3\.112\.115\.52\]/tutorial\.dhall}}
