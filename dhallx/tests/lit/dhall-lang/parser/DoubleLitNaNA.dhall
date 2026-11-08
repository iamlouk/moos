-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNaNA.dhall | FileCheck %s

-- CHECK: {{NaN}}
