-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeZoneLiteralA.dhall | FileCheck %s

-- CHECK: {{\(8 : 0\)}}
