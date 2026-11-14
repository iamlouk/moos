-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeZoneLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+08:00}}
