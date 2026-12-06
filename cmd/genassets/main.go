package main

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"math"
	"os"
	"path/filepath"
)

func clamp01(v float64) float64 {
	if v < 0 {
		return 0
	}
	if v > 1 {
		return 1
	}
	return v
}

func lerp(a, b, t float64) float64 { return a + (b-a)*t }

func distSeg(px, py, ax, ay, bx, by float64) float64 {
	dx, dy := bx-ax, by-ay
	l2 := dx*dx + dy*dy
	if l2 == 0 {
		return math.Hypot(px-ax, py-ay)
	}
	t := clamp01(((px-ax)*dx + (py-ay)*dy) / l2)
	return math.Hypot(px-(ax+t*dx), py-(ay+t*dy))
}

func sdRoundedRect(px, py, cx, cy, hw, hh, r float64) float64 {
	qx := math.Abs(px-cx) - (hw - r)
	qy := math.Abs(py-cy) - (hh - r)
	ox := math.Max(qx, 0)
	oy := math.Max(qy, 0)
	return math.Hypot(ox, oy) + math.Min(math.Max(qx, qy), 0) - r
}

func blendOver(dst color.NRGBA, src color.NRGBA) color.NRGBA {
	sa := float64(src.A) / 255.0
	da := float64(dst.A) / 255.0
	oa := sa + da*(1-sa)
	if oa <= 0.0001 {
		return color.NRGBA{}
	}
	r := (float64(src.R)*sa + float64(dst.R)*da*(1-sa)) / oa
	g := (float64(src.G)*sa + float64(dst.G)*da*(1-sa)) / oa
	b := (float64(src.B)*sa + float64(dst.B)*da*(1-sa)) / oa
	return color.NRGBA{
		R: uint8(math.Round(clamp01(r/255.0) * 255)),
		G: uint8(math.Round(clamp01(g/255.0) * 255)),
		B: uint8(math.Round(clamp01(b/255.0) * 255)),
		A: uint8(math.Round(clamp01(oa) * 255)),
	}
}

func renderIcon(size int) *image.NRGBA {
	img := image.NewNRGBA(image.Rect(0, 0, size, size))
	s := float64(size)
	cx, cy := s*0.5, s*0.5
	hw, hh := s*0.46, s*0.46
	radCorner := s * 0.21

	// Isometric hexagon vertices
	hexR := s * 0.305
	var hx, hy [6]float64
	for i := 0; i < 6; i++ {
		ang := (math.Pi / 180.0) * float64(60*i-90)
		hx[i] = cx + hexR*math.Cos(ang)
		hy[i] = cy + hexR*math.Sin(ang)
	}

	aa := math.Max(1.0, s/128.0)
	strokeHex := math.Max(1.3, s*0.030)
	strokeInner := math.Max(0.9, s*0.017)
	coreR := s * 0.088
	dotR := s * 0.044

	for y := 0; y < size; y++ {
		py := float64(y) + 0.5
		for x := 0; x < size; x++ {
			px := float64(x) + 0.5
			dRect := sdRoundedRect(px, py, cx, cy, hw, hh, radCorner)
			if dRect > aa {
				continue
			}

			// Base obsidian gradient
			tGrad := clamp01((px + py) / (2 * s))
			bg := color.NRGBA{
				R: uint8(lerp(24, 9, tGrad)),
				G: uint8(lerp(29, 11, tGrad)),
				B: uint8(lerp(44, 18, tGrad)),
				A: uint8(clamp01((aa-dRect)/(2*aa)) * 255),
			}

			// Radial indigo ambient glow
			dCenter := math.Hypot(px-cx, py-cy)
			glow := clamp01(1.0 - dCenter/(s*0.40))
			glow = glow * glow * 0.36
			bg = blendOver(bg, color.NRGBA{R: 99, G: 102, B: 241, A: uint8(glow * 255 * float64(bg.A) / 255.0)})

			// Outer crisp hairline border
			dBorder := math.Abs(dRect + s*0.012)
			if dBorder < aa*1.2 {
				ba := clamp01(1.0-dBorder/(aa*1.2)) * 0.28
				bg = blendOver(bg, color.NRGBA{R: 255, G: 255, B: 255, A: uint8(ba * 255)})
			}

			// Inner cube spokes (top, bottom-right, bottom-left)
			dSpoke := math.Min(
				distSeg(px, py, hx[0], hy[0], cx, cy),
				math.Min(
					distSeg(px, py, hx[2], hy[2], cx, cy),
					distSeg(px, py, hx[4], hy[4], cx, cy),
				),
			)
			if dSpoke < strokeInner+aa {
				sa := clamp01((strokeInner+aa-dSpoke)/(2*aa)) * 0.65
				bg = blendOver(bg, color.NRGBA{R: 224, G: 231, B: 255, A: uint8(sa * 255)})
			}

			// Hexagon perimeter stroke with indigo -> cyan gradient
			dHex := 1e9
			for i := 0; i < 6; i++ {
				j := (i + 1) % 6
				d := distSeg(px, py, hx[i], hy[i], hx[j], hy[j])
				if d < dHex {
					dHex = d
				}
			}
			if dHex < strokeHex+aa {
				ha := clamp01((strokeHex + aa - dHex) / (2 * aa))
				ht := clamp01((px - (cx - hexR)) / (2 * hexR))
				hr := uint8(lerp(129, 56, ht))
				hg := uint8(lerp(140, 189, ht))
				hb := uint8(lerp(248, 248, ht))
				bg = blendOver(bg, color.NRGBA{R: hr, G: hg, B: hb, A: uint8(ha * 255)})
			}

			// Luminous cyan core ring + bright white center
			if dCenter < coreR+aa {
				ca := clamp01((coreR + aa - dCenter) / (2 * aa))
				bg = blendOver(bg, color.NRGBA{R: 56, G: 189, B: 248, A: uint8(ca * 255)})
			}
			if dCenter < dotR+aa {
				da := clamp01((dotR + aa - dCenter) / (2 * aa))
				bg = blendOver(bg, color.NRGBA{R: 255, G: 255, B: 255, A: uint8(da * 255)})
			}

			img.SetNRGBA(x, y, bg)
		}
	}
	return img
}

func encodePNG(img image.Image) []byte {
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

func buildICO(sizes []int) ([]byte, [][]byte) {
	blobs := make([][]byte, len(sizes))
	for i, sz := range sizes {
		blobs[i] = encodePNG(renderIcon(sz))
	}
	var out bytes.Buffer
	binary.Write(&out, binary.LittleEndian, uint16(0))
	binary.Write(&out, binary.LittleEndian, uint16(1))
	binary.Write(&out, binary.LittleEndian, uint16(len(sizes)))
	offset := uint32(6 + 16*len(sizes))
	for i, sz := range sizes {
		dim := byte(sz)
		if sz >= 256 {
			dim = 0
		}
		out.WriteByte(dim)
		out.WriteByte(dim)
		out.WriteByte(0)
		out.WriteByte(0)
		binary.Write(&out, binary.LittleEndian, uint16(1))
		binary.Write(&out, binary.LittleEndian, uint16(32))
		binary.Write(&out, binary.LittleEndian, uint32(len(blobs[i])))
		binary.Write(&out, binary.LittleEndian, offset)
		offset += uint32(len(blobs[i]))
	}
	for _, b := range blobs {
		out.Write(b)
	}
	return out.Bytes(), blobs
}

// buildCOFFRsrc writes a minimal valid Windows COFF .syso file containing RT_ICON, RT_GROUP_ICON, and RT_MANIFEST.
func buildCOFFRsrc(machine uint16, sizes []int, pngBlobs [][]byte, manifest []byte) []byte {
	// Build RT_GROUP_ICON payload
	var grp bytes.Buffer
	binary.Write(&grp, binary.LittleEndian, uint16(0))
	binary.Write(&grp, binary.LittleEndian, uint16(1))
	binary.Write(&grp, binary.LittleEndian, uint16(len(sizes)))
	for i, sz := range sizes {
		dim := byte(sz)
		if sz >= 256 {
			dim = 0
		}
		grp.WriteByte(dim)
		grp.WriteByte(dim)
		grp.WriteByte(0)
		grp.WriteByte(0)
		binary.Write(&grp, binary.LittleEndian, uint16(1))
		binary.Write(&grp, binary.LittleEndian, uint16(32))
		binary.Write(&grp, binary.LittleEndian, uint32(len(pngBlobs[i])))
		binary.Write(&grp, binary.LittleEndian, uint16(i+1)) // RT_ICON id
	}

	type resItem struct {
		typeID uint32
		nameID uint32
		data   []byte
	}
	var items []resItem
	for i, b := range pngBlobs {
		items = append(items, resItem{typeID: 3, nameID: uint32(i + 1), data: b})
	}
	items = append(items, resItem{typeID: 14, nameID: 1, data: grp.Bytes()})
	items = append(items, resItem{typeID: 24, nameID: 1, data: manifest})

	// Group by typeID (sorted: 3, 14, 24)
	type typeGroup struct {
		typeID uint32
		items  []resItem
	}
	var groups []typeGroup
	for _, tid := range []uint32{3, 14, 24} {
		var grpItems []resItem
		for _, it := range items {
			if it.typeID == tid {
				grpItems = append(grpItems, it)
			}
		}
		groups = append(groups, typeGroup{typeID: tid, items: grpItems})
	}

	// Layout .rsrc section:
	// [Root Dir] [Type Dirs...] [Lang Dirs...] [Data Entries...] [Raw Data...]
	const dirHdr = 16
	const dirEnt = 8
	const dataEnt = 16

	rootSize := dirHdr + len(groups)*dirEnt
	off := rootSize

	typeDirOffs := make([]int, len(groups))
	for gi, g := range groups {
		typeDirOffs[gi] = off
		off += dirHdr + len(g.items)*dirEnt
	}

	langDirOffs := make([][]int, len(groups))
	for gi, g := range groups {
		langDirOffs[gi] = make([]int, len(g.items))
		for ii := range g.items {
			langDirOffs[gi][ii] = off
			off += dirHdr + dirEnt
		}
	}

	dataEntOffs := make([][]int, len(groups))
	for gi, g := range groups {
		dataEntOffs[gi] = make([]int, len(g.items))
		for ii := range g.items {
			dataEntOffs[gi][ii] = off
			off += dataEnt
		}
	}

	dataOffs := make([][]int, len(groups))
	for gi, g := range groups {
		dataOffs[gi] = make([]int, len(g.items))
		for ii, it := range g.items {
			if off%4 != 0 {
				off += 4 - (off % 4)
			}
			dataOffs[gi][ii] = off
			off += len(it.data)
		}
	}

	var rsrc bytes.Buffer
	writeDirHdr := func(numIDs uint16) {
		binary.Write(&rsrc, binary.LittleEndian, uint32(0))
		binary.Write(&rsrc, binary.LittleEndian, uint32(0))
		binary.Write(&rsrc, binary.LittleEndian, uint16(0))
		binary.Write(&rsrc, binary.LittleEndian, uint16(0))
		binary.Write(&rsrc, binary.LittleEndian, uint16(0))
		binary.Write(&rsrc, binary.LittleEndian, numIDs)
	}

	// Root directory
	writeDirHdr(uint16(len(groups)))
	for gi, g := range groups {
		binary.Write(&rsrc, binary.LittleEndian, g.typeID)
		binary.Write(&rsrc, binary.LittleEndian, uint32(0x80000000|typeDirOffs[gi]))
	}
	// Type directories
	for gi, g := range groups {
		writeDirHdr(uint16(len(g.items)))
		for ii, it := range g.items {
			binary.Write(&rsrc, binary.LittleEndian, it.nameID)
			binary.Write(&rsrc, binary.LittleEndian, uint32(0x80000000|langDirOffs[gi][ii]))
		}
	}
	// Language directories (0x0409 en-US)
	for gi, g := range groups {
		for ii := range g.items {
			writeDirHdr(1)
			binary.Write(&rsrc, binary.LittleEndian, uint32(0x0409))
			binary.Write(&rsrc, binary.LittleEndian, uint32(dataEntOffs[gi][ii]))
		}
	}
	// Data entries + relocations
	type reloc struct {
		vaddr uint32
	}
	var relocs []reloc
	for gi, g := range groups {
		for ii, it := range g.items {
			relocs = append(relocs, reloc{vaddr: uint32(rsrc.Len())})
			binary.Write(&rsrc, binary.LittleEndian, uint32(dataOffs[gi][ii])) // RVA patched by linker via ADDR32NB
			binary.Write(&rsrc, binary.LittleEndian, uint32(len(it.data)))
			binary.Write(&rsrc, binary.LittleEndian, uint32(0))
			binary.Write(&rsrc, binary.LittleEndian, uint32(0))
		}
	}
	// Raw payloads
	for gi, g := range groups {
		for ii, it := range g.items {
			for rsrc.Len() < dataOffs[gi][ii] {
				rsrc.WriteByte(0)
			}
			rsrc.Write(it.data)
		}
	}

	rsrcBytes := rsrc.Bytes()
	const fileHdrSize = 20
	const secHdrSize = 40
	rawPtr := uint32(fileHdrSize + secHdrSize)
	relocPtr := rawPtr + uint32(len(rsrcBytes))
	symPtr := relocPtr + uint32(len(relocs)*10)

	var coff bytes.Buffer
	// IMAGE_FILE_HEADER
	binary.Write(&coff, binary.LittleEndian, machine)
	binary.Write(&coff, binary.LittleEndian, uint16(1)) // NumberOfSections
	binary.Write(&coff, binary.LittleEndian, uint32(0))
	binary.Write(&coff, binary.LittleEndian, symPtr)
	binary.Write(&coff, binary.LittleEndian, uint32(1)) // 1 symbol: .rsrc
	binary.Write(&coff, binary.LittleEndian, uint16(0))
	binary.Write(&coff, binary.LittleEndian, uint16(0))

	// IMAGE_SECTION_HEADER (.rsrc)
	var secName [8]byte
	copy(secName[:], ".rsrc")
	coff.Write(secName[:])
	binary.Write(&coff, binary.LittleEndian, uint32(0))
	binary.Write(&coff, binary.LittleEndian, uint32(0))
	binary.Write(&coff, binary.LittleEndian, uint32(len(rsrcBytes)))
	binary.Write(&coff, binary.LittleEndian, rawPtr)
	binary.Write(&coff, binary.LittleEndian, relocPtr)
	binary.Write(&coff, binary.LittleEndian, uint32(0))
	binary.Write(&coff, binary.LittleEndian, uint16(len(relocs)))
	binary.Write(&coff, binary.LittleEndian, uint16(0))
	binary.Write(&coff, binary.LittleEndian, uint32(0x40000040)) // INITIALIZED_DATA | READ

	coff.Write(rsrcBytes)

	// Relocations: IMAGE_REL_AMD64_ADDR32NB = 0x0003, IMAGE_REL_ARM64_ADDR32NB = 0x0002
	relType := uint16(3)
	if machine == 0xAA64 {
		relType = 2
	}
	for _, r := range relocs {
		binary.Write(&coff, binary.LittleEndian, r.vaddr)
		binary.Write(&coff, binary.LittleEndian, uint32(0)) // SymbolTableIndex = 0 (.rsrc)
		binary.Write(&coff, binary.LittleEndian, relType)
	}

	// Symbol table (1 entry: .rsrc)
	coff.Write(secName[:])
	binary.Write(&coff, binary.LittleEndian, uint32(0))
	binary.Write(&coff, binary.LittleEndian, int16(1))
	binary.Write(&coff, binary.LittleEndian, uint16(0))
	coff.WriteByte(3) // IMAGE_SYM_CLASS_STATIC
	coff.WriteByte(0)

	// String table size (4 bytes minimum)
	binary.Write(&coff, binary.LittleEndian, uint32(4))

	return coff.Bytes()
}

const appManifest = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="ForgeLlama.Studio" type="win32"/>
  <description>ForgeLlama Studio — Native Local LLM Workstation</description>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v2">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>`

func main() {
	assetDir := filepath.Join("ui", "assets")
	if err := os.MkdirAll(assetDir, 0755); err != nil {
		panic(err)
	}

	png256 := encodePNG(renderIcon(256))
	if err := os.WriteFile(filepath.Join(assetDir, "forgellama.png"), png256, 0644); err != nil {
		panic(err)
	}

	// Extra icon sizes for macOS .icns packaging in CI
	png512 := encodePNG(renderIcon(512))
	if err := os.WriteFile(filepath.Join(assetDir, "forgellama-512.png"), png512, 0644); err != nil {
		panic(err)
	}

	sizes := []int{16, 32, 48, 256}
	icoBytes, blobs := buildICO(sizes)
	if err := os.WriteFile(filepath.Join(assetDir, "forgellama.ico"), icoBytes, 0644); err != nil {
		panic(err)
	}

	sysoAmd64 := buildCOFFRsrc(0x8664, sizes, blobs, []byte(appManifest))
	if err := os.WriteFile("rsrc_windows_amd64.syso", sysoAmd64, 0644); err != nil {
		panic(err)
	}

	sysoArm64 := buildCOFFRsrc(0xAA64, sizes, blobs, []byte(appManifest))
	if err := os.WriteFile("rsrc_windows_arm64.syso", sysoArm64, 0644); err != nil {
		panic(err)
	}

	fmt.Printf("Generated ui/assets/forgellama.png (%d B), forgellama.ico (%d B), rsrc_windows_amd64.syso (%d B), rsrc_windows_arm64.syso (%d B)\n",
		len(png256), len(icoBytes), len(sysoAmd64), len(sysoArm64))
}
