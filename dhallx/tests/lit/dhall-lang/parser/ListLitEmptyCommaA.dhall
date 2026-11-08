-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmptyCommaA.dhall | FileCheck %s

-- CHECK: {{\(\[\] : List Bool\)}}
