-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeLiteralA.dhall | FileCheck %s

-- CHECK: {{\(12 : \(0 : 0\)\)}}
