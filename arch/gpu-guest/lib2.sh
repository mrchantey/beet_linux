shot() { /host/shot /host/out/$1.ppm 2>&1 | grep -v "XR24" | tail -3; echo "$1 $(md5sum < /host/out/$1.ppm | cut -c1-8)"; }
