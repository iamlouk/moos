-- RUN: %dhall --parse %lang/tests/parser/success/recordA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\([{] foo = \+1, bar = 2, baz = True [}] : [{] foo : Integer, bar : Natural, baz : Bool [}]\)}}
