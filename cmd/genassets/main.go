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

type pt struct{ x, y float64 }

func pointInPoly(px, py float64, poly []pt) bool {
	inside := false
	n := len(poly)
	j := n - 1
	for i := 0; i < n; i++ {
		xi, yi := poly[i].x, poly[i].y
		xj, yj := poly[j].x, poly[j].y
		if ((yi > py) != (yj > py)) && (px < (xj-xi)*(py-yi)/(yj-yi)+xi) {
			inside = !inside
		}
		j = i
	}
	return inside
}

func distPolyEdge(px, py float64, poly []pt) float64 {
	best := 1e9
	n := len(poly)
	for i := 0; i < n; i++ {
		j := (i + 1) % n
		d := distSeg(px, py, poly[i].x, poly[i].y, poly[j].x, poly[j].y)
		if d < best {
			best = d
		}
	}
	return best
}

func lerpColor(a, b color.NRGBA, t float64) color.NRGBA {
	t = clamp01(t)
	return color.NRGBA{
		R: uint8(math.Round(lerp(float64(a.R), float64(b.R), t))),
		G: uint8(math.Round(lerp(float64(a.G), float64(b.G), t))),
		B: uint8(math.Round(lerp(float64(a.B), float64(b.B), t))),
		A: uint8(math.Round(lerp(float64(a.A), float64(b.A), t))),
	}
}

func sampleIcon(u, v float64) color.NRGBA {
	// Normalized 0..100 coordinates
	px, py := u*100.0, v*100.0
	dRect := sdRoundedRect(px, py, 50, 50, 46, 46, 22)
	if dRect > 0 {
		return color.NRGBA{}
	}

	// Deep machined obsidian-titanium squircle chassis
	tBg := clamp01((px*0.55 + py*1.15) / 165.0)
	col := lerpColor(color.NRGBA{20, 25, 42, 255}, color.NRGBA{7, 9, 14, 255}, tBg)

	// Subtle architectural top-left indigo-cyan ambient aura
	dAura := math.Hypot((px-48)/1.15, (py-36)/1.0)
	if dAura < 46 {
		g := clamp01(1.0 - dAura/46.0)
		g = g * g * 0.34
		auraCol := lerpColor(color.NRGBA{99, 102, 241, 255}, color.NRGBA{56, 189, 248, 255}, clamp01((px-25)/50.0))
		auraCol.A = uint8(g * 255)
		col = blendOver(col, auraCol)
	}

	// Warm molten forge glow rising smoothly behind the lower crest
	dForge := math.Hypot((px-50)/1.1, (py-76)/0.85)
	if dForge < 40 {
		g := clamp01(1.0 - dForge/40.0)
		g = g * g * 0.42
		forgeCol := lerpColor(color.NRGBA{251, 146, 60, 255}, color.NRGBA{239, 68, 68, 255}, clamp01((py-62)/28.0))
		forgeCol.A = uint8(g * 255)
		col = blendOver(col, forgeCol)
	}

	// Crisp subtle circular emblem ring behind the mark (gives luxury precision feel)
	dRing := math.Abs(math.Hypot(px-50, py-50) - 37.5)
	if dRing < 0.75 {
		ringA := clamp01(1.0-dRing/0.75) * 0.14
		col = blendOver(col, color.NRGBA{224, 231, 255, uint8(ringA * 255)})
	}

	// Precision machined inner edge bevel
	if dRect > -2.1 {
		topBoost := clamp01(1.0 - py/72.0)
		rimA := clamp01((2.1+dRect)/2.1) * (0.10 + 0.24*topBoost)
		rimCol := lerpColor(color.NRGBA{148, 163, 184, 255}, color.NRGBA{226, 232, 240, 255}, topBoost)
		rimCol.A = uint8(rimA * 255)
		col = blendOver(col, rimCol)
	}

	// Unified Origami ForgeLlama Emblem (all shared vertices snapped cleanly; zero gaps, no cartoon eye!)
	// Noble slender Llama profile rising gracefully from a forged molten-amber crest.
	// Key shared vertices:
	//   earBackTip(47.5, 14.5), earFrontTip(37.5, 16.0)
	//   crownBack(36.0, 32.5), crownMid(45.5, 29.0), browTop(54.5, 29.5)
	//   muzzleTop(73.0, 36.0), muzzleTip(71.0, 42.5), chin(56.5, 43.5)
	//   throat(51.5, 47.0), chestMid(55.5, 65.0), chestLow(62.0, 81.0)
	//   backMid(31.5, 52.0), backLow(26.5, 75.5), centerSpine(44.5, 58.5), forgeApex(46.5, 84.0)

	// 1. Back swept Llama ear (deep royal indigo)
	backEar := []pt{{44.5, 30.0}, {49.5, 14.5}, {53.0, 29.5}}
	// 2. Front alert Llama ear (luminous violet-cyan)
	frontEar := []pt{{36.0, 32.5}, {38.0, 15.5}, {45.5, 29.0}}
	// 3. Upper back neck shadow plane (deep obsidian-indigo)
	neckBack := []pt{{36.0, 32.5}, {45.5, 29.0}, {44.5, 58.5}, {31.5, 52.0}}
	// 4. Lower forged back sweep (rich indigo -> molten violet-ember transition)
	neckBackLow := []pt{{31.5, 52.0}, {44.5, 58.5}, {46.5, 84.0}, {26.5, 76.5}}
	// 5. Crown & temple facet (bright electric indigo -> sky blue)
	crownFacet := []pt{{45.5, 29.0}, {55.0, 29.5}, {51.5, 47.0}, {44.5, 58.5}}
	// 6. Slender Llama muzzle upper plane (snapped flush to crownFacet edge!)
	muzzleUpper := []pt{{54.8, 29.5}, {73.5, 36.2}, {71.5, 41.2}, {52.5, 41.2}}
	// 7. Muzzle lower jaw bevel (snapped flush to throat vertex!)
	muzzleLower := []pt{{52.5, 41.2}, {71.5, 41.2}, {66.5, 44.5}, {51.4, 47.0}}
	// 8. Front sunlit neck & chest plane (vivid cyan -> indigo)
	chestFront := []pt{{44.5, 58.5}, {51.5, 47.0}, {55.5, 65.5}, {46.5, 84.0}}
	// 9. Molten Forge Flame Ribbon sweeping dynamically across the lower chest (amber -> gold -> coral!)
	forgeRibbonUpper := []pt{{44.5, 58.5}, {55.5, 65.5}, {70.5, 74.5}, {46.5, 84.0}}
	// 10. Molten Forge Anvil Crest base blade (warm fiery amber-orange anchoring the emblem)
	forgeBlade := []pt{{26.5, 76.5}, {46.5, 84.0}, {70.5, 74.5}, {63.5, 84.5}, {35.5, 84.5}}
	// 11. Subtle forged spark diamond above the molten chest sweep
	sparkDiamond := []pt{{66.0, 62.0}, {69.0, 55.5}, {72.0, 62.0}, {69.0, 66.5}}
	// 12. Subtle recessed angular glint cleanly inside cheek plane
	browGlint := []pt{{55.2, 34.6}, {60.2, 35.6}, {58.4, 37.6}, {54.8, 36.8}}

	if pointInPoly(px, py, backEar) {
		t := clamp01((py - 14.5) / 15.5)
		col = blendOver(col, lerpColor(color.NRGBA{129, 140, 248, 255}, color.NRGBA{67, 56, 202, 255}, t))
	}
	if pointInPoly(px, py, neckBackLow) {
		t := clamp01((py - 52.0) / 32.0)
		col = blendOver(col, lerpColor(color.NRGBA{67, 56, 202, 255}, color.NRGBA{124, 45, 18, 255}, t*0.85))
	}
	if pointInPoly(px, py, neckBack) {
		t := clamp01((py - 29.0) / 29.5)
		col = blendOver(col, lerpColor(color.NRGBA{99, 102, 241, 255}, color.NRGBA{55, 48, 163, 255}, t))
	}
	if pointInPoly(px, py, crownFacet) {
		t := clamp01((py - 29.0) / 29.5)
		col = blendOver(col, lerpColor(color.NRGBA{129, 140, 248, 255}, color.NRGBA{56, 189, 248, 255}, t))
	}
	if pointInPoly(px, py, chestFront) {
		t := clamp01((py - 47.0) / 37.0)
		col = blendOver(col, lerpColor(color.NRGBA{56, 189, 248, 255}, color.NRGBA{99, 102, 241, 255}, t))
	}
	if pointInPoly(px, py, muzzleLower) {
		t := clamp01((px - 51.5) / 20.0)
		col = blendOver(col, lerpColor(color.NRGBA{14, 116, 144, 255}, color.NRGBA{56, 189, 248, 255}, t))
	}
	if pointInPoly(px, py, muzzleUpper) {
		t := clamp01((px - 53.5) / 20.0)
		col = blendOver(col, lerpColor(color.NRGBA{125, 211, 252, 255}, color.NRGBA{240, 249, 255, 255}, t))
	}
	if pointInPoly(px, py, frontEar) {
		t := clamp01((py - 15.5) / 17.0)
		col = blendOver(col, lerpColor(color.NRGBA{224, 242, 254, 255}, color.NRGBA{99, 102, 241, 255}, t))
	}
	if pointInPoly(px, py, forgeRibbonUpper) {
		t := clamp01((px - 44.5) / 26.0)
		col = blendOver(col, lerpColor(color.NRGBA{251, 191, 36, 255}, color.NRGBA{249, 115, 22, 255}, t))
	}
	if pointInPoly(px, py, forgeBlade) {
		t := clamp01((px - 26.5) / 44.0)
		col = blendOver(col, lerpColor(color.NRGBA{234, 88, 12, 255}, color.NRGBA{253, 224, 71, 255}, t))
	}
	if pointInPoly(px, py, sparkDiamond) {
		t := clamp01((py - 56.0) / 10.0)
		col = blendOver(col, lerpColor(color.NRGBA{254, 252, 232, 255}, color.NRGBA{245, 158, 11, 255}, t))
	}
	if pointInPoly(px, py, browGlint) {
		col = blendOver(col, color.NRGBA{11, 15, 28, 215})
	}

	// Ultra-fine metallic specular ridge line along the nose bridge & molten fold
	for _, seg := range [][4]float64{
		{55.0, 29.5, 73.5, 36.2},
		{44.5, 58.5, 70.5, 74.5},
	} {
		if d := distSeg(px, py, seg[0], seg[1], seg[2], seg[3]); d < 0.55 {
			a := clamp01(1.0-d/0.55) * 0.6
			col = blendOver(col, color.NRGBA{255, 255, 255, uint8(a * 255)})
		}
	}
	_ = distPolyEdge

	return col
}

func renderIcon(size int) *image.NRGBA {
	img := image.NewNRGBA(image.Rect(0, 0, size, size))
	// 4x4 supersampling for razor-sharp anti-aliased edges at every size (16px..512px)
	const ss = 4
	inv := 1.0 / float64(size*ss)
	for y := 0; y < size; y++ {
		for x := 0; x < size; x++ {
			var rSum, gSum, bSum, aSum float64
			for sy := 0; sy < ss; sy++ {
				v := (float64(y*ss+sy) + 0.5) * inv
				for sx := 0; sx < ss; sx++ {
					u := (float64(x*ss+sx) + 0.5) * inv
					c := sampleIcon(u, v)
					af := float64(c.A) / 255.0
					rSum += float64(c.R) * af
					gSum += float64(c.G) * af
					bSum += float64(c.B) * af
					aSum += af
				}
			}
			const n = float64(ss * ss)
			avgA := aSum / n
			if avgA <= 0.0001 {
				continue
			}
			img.SetNRGBA(x, y, color.NRGBA{
				R: uint8(math.Round(clamp01(rSum/(aSum*255.0)) * 255)),
				G: uint8(math.Round(clamp01(gSum/(aSum*255.0)) * 255)),
				B: uint8(math.Round(clamp01(bSum/(aSum*255.0)) * 255)),
				A: uint8(math.Round(clamp01(avgA) * 255)),
			})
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
