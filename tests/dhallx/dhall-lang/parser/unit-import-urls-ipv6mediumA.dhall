-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipv6mediumA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://\[2001:db8:85a3::8a2e:370:7334\]/tutorial\.dhall}}
