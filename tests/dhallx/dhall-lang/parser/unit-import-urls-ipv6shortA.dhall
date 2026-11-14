-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipv6shortA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://\[::\]/index\.dhall}}
