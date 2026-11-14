-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipv6verylongA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{http://\[AAAA:BBBB:CCCC:DDDD:EEEE:FFFF:0000::\]/tutorial\.dhall}}
