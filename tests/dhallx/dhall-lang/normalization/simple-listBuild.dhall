-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/listBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = \[True, False\], example1 = \[True, False\], example2 = \\id : \(forall \(a : Type\) -> a -> a\) -> id \(List Bool\) \[True, False\] [}]}}
