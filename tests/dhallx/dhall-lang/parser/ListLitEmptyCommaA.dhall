-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmptyCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(\[\] : List Bool\)}}
