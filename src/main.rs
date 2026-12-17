// meowsystem-performance — o modo performance na topbar do COSMIC.
//
// Na barra, o ponteiro do perfil de energia do system76-power. No popup, os
// três perfis, o modo gráfico e a NVIDIA, nas cores do pack quando ele as traz.
// Trocar perfil é na hora; trocar modo gráfico pede confirmação e só vale
// depois de reiniciar, e o popup diz isso até o reinício acontecer.

mod energia;
mod maquina;
mod modelo;
mod sistema;
mod tema;

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use cosmic::app::Core;
use cosmic::applet::{menu_button, padded_control};
use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet};
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::{Alignment, Background, Color, Length, Limits, Subscription, window, window::Id};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{Column, Row, button, divider, icon, svg, text};
use cosmic::{Action, Element, Task, theme};

use energia::{Leitura, System76};
use maquina::{Comandos, EstadoMaquina, Linha, Selo};
use modelo::{Arte, Curva, EstadoGpu, ModoGrafico, Perfil};
use tema::Tema;

/// O `app_id`: o basename do `.desktop` que o cosmic-panel procura.
const ID: &str = "io.github.meowsystem.Performance";
/// O estado do applet em `~/.local/state/cosmic/<ID>/v1/`: só a fotografia do
/// modo gráfico em que este boot começou.
const NS_ESTADO_V: u64 = 1;

const ARTE_DESEMPENHO: &[u8] = include_bytes!("../data/icones/performance-desempenho-symbolic.svg");
const ARTE_EQUILIBRADO: &[u8] = include_bytes!("../data/icones/performance-equilibrado-symbolic.svg");
const ARTE_ECONOMIA: &[u8] = include_bytes!("../data/icones/performance-economia-symbolic.svg");
const ARTE_GPU: &[u8] = include_bytes!("../data/icones/performance-gpu-symbolic.svg");
const ARTE_GRAFICO: &[u8] = include_bytes!("../data/icones/performance-grafico-symbolic.svg");
const ARTE_REINICIAR: &[u8] = include_bytes!("../data/icones/performance-reiniciar-symbolic.svg");

const ICONE_ROTULO: u16 = 16;
/// O perfil pode mudar por fora (o `nitro-profiled` troca na tomada): a barra
/// confere a cada 5 s. A NVIDIA só é lida com o popup aberto.
const PASSO_LEITURA: Duration = Duration::from_secs(5);
const PASSO_GPU: Duration = Duration::from_secs(3);

const SYS: &str = "/sys";

fn arte_embutida(a: Arte) -> &'static [u8] {
    match a {
        Arte::Desempenho => ARTE_DESEMPENHO,
        Arte::Equilibrado => ARTE_EQUILIBRADO,
        Arte::Economia => ARTE_ECONOMIA,
        Arte::Gpu => ARTE_GPU,
        Arte::Grafico => ARTE_GRAFICO,
        Arte::Reiniciar => ARTE_REINICIAR,
    }
}

fn arte_do_perfil(p: Option<Perfil>) -> Arte {
    match p {
        Some(Perfil::Desempenho) => Arte::Desempenho,
        Some(Perfil::Economia) => Arte::Economia,
        _ => Arte::Equilibrado,
    }
}

fn arte_do_tema(a: Arte) -> icon::Handle {
    let nomeado = icon::from_name(a.icone()).fallback(None);
    match nomeado.clone().path() {
        Some(_) => nomeado.handle(),
        None => icon::from_svg_bytes(arte_embutida(a)).symbolic(true),
    }
}

fn artes_do_tema() -> [icon::Handle; 6] {
    Arte::TODAS.map(arte_do_tema)
}

fn selo(arte: icon::Handle) -> Element<'static, Message> {
    icon::icon(arte).size(ICONE_ROTULO).into()
}

fn cor_do_acento(t: &cosmic::Theme) -> Color {
    t.cosmic().accent.base.into()
}

fn svg_no_acento() -> theme::Svg {
    theme::Svg::Custom(Rc::new(|t| svg::Style {
        color: Some(cor_do_acento(t)),
    }))
}

fn texto_no_acento() -> theme::Text {
    theme::Text::Custom(|t| cosmic::iced::widget::text::Style {
        color: Some(cor_do_acento(t)),
        ..Default::default()
    })
}

fn svg_no_alerta() -> theme::Svg {
    theme::Svg::Custom(Rc::new(|t| svg::Style {
        color: Some(t.cosmic().warning_text_color().into()),
    }))
}

fn texto_no_alerta() -> theme::Text {
    theme::Text::Custom(|t| cosmic::iced::widget::text::Style {
        color: Some(t.cosmic().warning_text_color().into()),
        ..Default::default()
    })
}

fn estilo_do_marcado(t: &cosmic::Theme) -> button::Style {
    let c = t.cosmic();
    let mut s = button::Style::new();
    s.background = Some(Background::Color(c.accent_button.base.into()));
    s.text_color = Some(c.accent_button.on.into());
    s.icon_color = Some(c.accent_button.on.into());
    s.border_radius = c.corner_radii.radius_xl.into();
    s
}

fn botao_marcado() -> theme::Button {
    theme::Button::Custom {
        active: Box::new(|_, t| estilo_do_marcado(t)),
        disabled: Box::new(estilo_do_marcado),
        hovered: Box::new(|_, t| estilo_do_marcado(t)),
        pressed: Box::new(|_, t| estilo_do_marcado(t)),
    }
}

struct Applet {
    core: Core,
    popup: Option<Id>,
    energia: System76,
    maquina: Comandos,
    estado_maquina: EstadoMaquina,
    lendo_maquina: bool,
    aplicando_maquina: bool,
    /// A curva que se clicou e ainda não entrou.
    trocando_curva: Option<Curva>,
    perfil: Option<Perfil>,
    /// O último erro do daemon (polkit, daemon fora do ar), como dica curta.
    erro: Option<String>,
    trocando_perfil: bool,
    /// `None` num desktop sem troca de placa.
    grafico: Option<ModoGrafico>,
    grafico_no_boot: Option<ModoGrafico>,
    modulo_nvidia: bool,
    /// O modo que ela clicou e ainda não confirmou.
    confirmar: Option<ModoGrafico>,
    trocando_grafico: Option<ModoGrafico>,
    gpu: Option<EstadoGpu>,
    sondando: bool,
    estado: Option<Config>,
    tema: Tema,
    artes: [icon::Handle; 6],
}

#[derive(Clone, Debug)]
enum Message {
    AbreFecha,
    PopupFechou(Id),
    Tique,
    Leu(Leitura),
    Escolher(Perfil),
    PerfilTrocado(Result<Perfil, String>),
    PedirGrafico(ModoGrafico),
    Confirmar,
    Cancelar,
    GraficoTrocado(Result<ModoGrafico, String>),
    TiqueGpu,
    Gpu(EstadoGpu),
    LeuMaquina(EstadoMaquina),
    MaquinaAplicada(EstadoMaquina),
    EscolherCurva(Perfil, Curva),
    CurvaTrocada(EstadoMaquina, Option<String>),
    /// A dica da barra abre e fecha por superfície própria.
    Surface(cosmic::surface::Action),
}

impl Applet {
    fn ler(&self) -> Task<Action<Message>> {
        let e = self.energia.clone();
        cosmic::task::future(async move { Message::Leu(energia::ler(&e).await) })
    }

    fn ler_maquina(&mut self) -> Task<Action<Message>> {
        if self.lendo_maquina {
            return Task::none();
        }
        self.lendo_maquina = true;
        let m = self.maquina.clone();
        cosmic::task::future(async move { Message::LeuMaquina(maquina::ler(&m).await) })
    }

    fn aplicar_maquina(&mut self, perfil: Perfil) -> Task<Action<Message>> {
        if self.aplicando_maquina || perfil != Perfil::Desempenho {
            return Task::none();
        }
        self.aplicando_maquina = true;
        let m = self.maquina.clone();
        cosmic::task::future(async move {
            Message::MaquinaAplicada(maquina::depois_do_perfil(&m, perfil).await.unwrap_or_default())
        })
    }

    fn sondar(&mut self) -> Task<Action<Message>> {
        if self.sondando {
            return Task::none();
        }
        self.sondando = true;
        cosmic::task::future(async move {
            let estado = tokio::task::spawn_blocking(|| sistema::sondar_gpu(Path::new(SYS), sistema::nvidia_smi))
                .await
                .unwrap_or(EstadoGpu::SemResposta);
            Message::Gpu(estado)
        })
    }

    /// A fotografia do boot, lida e gravada no estado uma vez por boot.
    fn fotografar(&mut self, configurado: ModoGrafico) {
        if self.grafico_no_boot.is_some() {
            return;
        }
        let Some(boot) = sistema::id_do_boot() else {
            self.grafico_no_boot = Some(configurado);
            return;
        };
        let gravada = self.estado.as_ref().and_then(|e| {
            let b = e.get::<String>("boot").ok()?;
            let m = ModoGrafico::do_daemon(&e.get::<String>("modo").ok()?)?;
            Some((b, m))
        });
        let (modo, gravar) =
            modelo::fotografia_do_boot(gravada.as_ref().map(|(b, m)| (b.as_str(), *m)), &boot, configurado);
        if gravar && let Some(e) = self.estado.as_ref() {
            let _ = e.set::<String>("boot", boot);
            let _ = e.set::<String>("modo", modo.para_daemon().to_string());
        }
        self.grafico_no_boot = Some(modo);
    }

    fn reinicio_pendente(&self) -> Option<ModoGrafico> {
        let (cfg, boot) = (self.grafico?, self.grafico_no_boot?);
        modelo::reinicio_pendente(cfg, boot, self.modulo_nvidia).then_some(cfg)
    }

    fn arte(&self, a: Arte) -> icon::Handle {
        self.artes[a as usize].clone()
    }

    fn linha(arte: icon::Handle, rotulo: String, valor: Option<String>) -> Element<'static, Message> {
        let mut r = Row::new()
            .push(selo(arte))
            .push(text::body(rotulo).width(Length::Fill))
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(v) = valor {
            r = r.push(text::body(v));
        }
        r.into()
    }

    fn bloco_perfis(&self) -> Element<'_, Message> {
        let mut col = Column::new();
        for p in Perfil::TODOS {
            let marcado = self.perfil == Some(p);
            let arte = icon::icon(self.arte(arte_do_perfil(Some(p)))).size(ICONE_ROTULO);
            let nome = text::body(p.nome()).width(Length::Fill);
            let mut linha = Row::new().spacing(8).align_y(Alignment::Center);
            if marcado {
                linha = linha
                    .push(arte.class(svg_no_acento()))
                    .push(nome.class(texto_no_acento()))
                    .push(
                        icon::from_name("object-select-symbolic")
                            .size(ICONE_ROTULO)
                            .icon()
                            .class(svg_no_acento()),
                    );
            } else {
                linha = linha.push(arte).push(nome);
            }
            let pode = !self.trocando_perfil && !marcado;
            col = col.push(menu_button(linha).on_press_maybe(pode.then_some(Message::Escolher(p))));
        }
        col.into()
    }

    /// A curva das ventoinhas do perfil no ar; some onde o NBFC não as comanda.
    fn bloco_ventoinhas(&self) -> Option<Element<'_, Message>> {
        let perfil = self.perfil?;
        let atual = self.trocando_curva.or(self.estado_maquina.curva_do(perfil))?;
        let livre = self.trocando_curva.is_none() && !self.trocando_perfil;
        let mut opcoes = Row::new().spacing(8);
        for c in Curva::TODAS {
            let mut b = button::standard(c.nome());
            if c == atual {
                b = b.class(botao_marcado());
            }
            opcoes = opcoes.push(b.on_press_maybe((livre && c != atual).then_some(Message::EscolherCurva(perfil, c))));
        }
        let titulo = Row::new()
            .push(icon::from_name("sensors-fan-symbolic").size(ICONE_ROTULO).symbolic(true).icon())
            .push(text::body("Ventoinhas").width(Length::Fill))
            .push(text::body(perfil.nome()))
            .spacing(8)
            .align_y(Alignment::Center);
        Some(Column::new().push(padded_control(titulo)).push(padded_control(opcoes)).into())
    }

    fn bloco_grafico(&self) -> Option<Element<'_, Message>> {
        let atual = self.grafico?;
        let mut col = Column::new().push(padded_control(Self::linha(self.arte(Arte::Grafico), "Modo gráfico".into(), None)));
        let mut opcoes = Row::new().spacing(8);
        for m in ModoGrafico::OFERECIDOS {
            let livre = self.trocando_grafico.is_none() && m != atual;
            let mut b = button::standard(m.nome());
            if m == atual {
                b = b.class(botao_marcado());
            }
            opcoes = opcoes.push(b.on_press_maybe(livre.then_some(Message::PedirGrafico(m))));
        }
        if atual == ModoGrafico::Computacao {
            opcoes = opcoes.push(text::body(atual.nome()));
        }
        col = col.push(padded_control(opcoes));

        if let Some(m) = self.trocando_grafico {
            col = col.push(padded_control(text::caption(format!("Trocando para {}…", m.nome()))));
        } else if let Some(m) = self.confirmar {
            col = col.push(padded_control(
                Column::new()
                    .push(text::caption(format!("{} só vale depois de reiniciar.", m.nome())))
                    .push(
                        Row::new()
                            .push(button::suggested("Trocar").on_press(Message::Confirmar))
                            .push(button::standard("Cancelar").on_press(Message::Cancelar))
                            .spacing(8),
                    )
                    .spacing(8),
            ));
        } else if let Some(m) = self.reinicio_pendente() {
            col = col.push(padded_control(
                Row::new()
                    .push(selo(self.arte(Arte::Reiniciar)))
                    .push(text::caption(format!("Reinicie para usar o modo {}.", m.nome())).width(Length::Fill))
                    .spacing(8)
                    .align_y(Alignment::Center),
            ));
        }
        Some(col.into())
    }

    fn bloco_maquina(&self) -> Option<Element<'_, Message>> {
        let linhas = self.estado_maquina.linhas();
        if linhas.is_empty() {
            return None;
        }
        let mut col = Column::new();
        for l in linhas {
            col = col.push(padded_control(self.linha_da_maquina(l)));
        }
        Some(col.into())
    }

    fn linha_da_maquina(&self, l: Linha) -> Element<'_, Message> {
        let arte = match l.selo {
            Selo::Gpu => icon::icon(self.arte(Arte::Gpu)),
            Selo::Tema(nome) => icon::from_name(nome).size(ICONE_ROTULO).symbolic(true).icon(),
        }
        .size(ICONE_ROTULO);
        let valor = text::body(l.valor).wrapping(Wrapping::None);
        let mut linha = Row::new().spacing(8).align_y(Alignment::Center);
        linha = if l.alerta {
            linha.push(arte.class(svg_no_alerta())).push(text::body(l.rotulo).width(Length::Fill)).push(valor.class(texto_no_alerta()))
        } else {
            linha.push(arte).push(text::body(l.rotulo).width(Length::Fill)).push(valor)
        };
        cosmic::widget::tooltip::tooltip(linha, text::body(l.dica), cosmic::widget::tooltip::Position::Bottom).into()
    }

    fn bloco_gpu(&self) -> Option<Element<'_, Message>> {
        let (nome, valor) = match self.gpu.as_ref()? {
            EstadoGpu::Desligada => return None,
            EstadoGpu::Dormindo => ("NVIDIA".to_string(), "Dormindo".to_string()),
            EstadoGpu::SemResposta => ("NVIDIA".to_string(), "Sem resposta".to_string()),
            EstadoGpu::Ativa(l) => (modelo::nome_curto_da_gpu(&l.nome), modelo::resumo_da_gpu(l)),
        };
        let linha = Row::new()
            .push(selo(self.arte(Arte::Gpu)))
            .push(
                text::body(nome)
                    .width(Length::Fill)
                    .wrapping(Wrapping::None)
                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
            )
            .push(text::body(valor).wrapping(Wrapping::None))
            .spacing(8)
            .align_y(Alignment::Center);
        Some(padded_control(linha).into())
    }
}

impl cosmic::Application for Applet {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Action<Self::Message>>) {
        let mut applet = Self {
            core,
            popup: None,
            energia: System76::default(),
            maquina: Comandos::default(),
            estado_maquina: EstadoMaquina::default(),
            lendo_maquina: false,
            aplicando_maquina: false,
            trocando_curva: None,
            perfil: None,
            erro: None,
            trocando_perfil: false,
            grafico: None,
            grafico_no_boot: None,
            modulo_nvidia: sistema::modulo_nvidia_carregado(Path::new(SYS)),
            confirmar: None,
            trocando_grafico: None,
            gpu: None,
            sondando: false,
            estado: Config::new_state(ID, NS_ESTADO_V).ok(),
            tema: Tema::load(ID),
            artes: artes_do_tema(),
        };
        let cores = applet.aplicar_tema(cosmic::theme::active().cosmic().is_dark, false);
        let t = applet.ler();
        let m = applet.ler_maquina();
        (applet, Task::batch([cores, t, m]))
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::PopupFechou(id))
    }

    fn update(&mut self, message: Message) -> Task<Action<Self::Message>> {
        match message {
            Message::AbreFecha => return self.abre_fecha(),
            Message::PopupFechou(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    self.confirmar = None;
                }
            }
            Message::Tique => {
                self.modulo_nvidia = sistema::modulo_nvidia_carregado(Path::new(SYS));
                return Task::batch([self.ler(), self.ler_maquina()]);
            }
            Message::Leu(l) => {
                match l.perfil {
                    Ok(p) if !self.trocando_perfil => {
                        self.perfil = Some(p);
                        self.erro = None;
                    }
                    Ok(_) => {}
                    Err(e) => self.erro = Some(e),
                }
                if self.trocando_grafico.is_none() {
                    self.grafico = l.grafico;
                }
                if let Some(m) = self.grafico {
                    self.fotografar(m);
                }
            }
            Message::Escolher(p) => {
                self.trocando_perfil = true;
                let e = self.energia.clone();
                return cosmic::task::future(async move {
                    Message::PerfilTrocado(energia::aplicar_perfil(&e, p).await)
                });
            }
            Message::PerfilTrocado(r) => {
                self.trocando_perfil = false;
                match r {
                    Ok(p) => {
                        self.perfil = Some(p);
                        self.erro = None;
                        return self.aplicar_maquina(p);
                    }
                    Err(e) => self.erro = Some(e),
                }
            }
            Message::PedirGrafico(m) => self.confirmar = Some(m),
            Message::Cancelar => self.confirmar = None,
            Message::Confirmar => {
                if let Some(m) = self.confirmar.take() {
                    self.trocando_grafico = Some(m);
                    let e = self.energia.clone();
                    return cosmic::task::future(async move {
                        Message::GraficoTrocado(energia::aplicar_grafico(&e, m).await)
                    });
                }
            }
            Message::GraficoTrocado(r) => {
                self.trocando_grafico = None;
                match r {
                    Ok(m) => {
                        self.grafico = Some(m);
                        self.erro = None;
                    }
                    Err(e) => self.erro = Some(e),
                }
            }
            Message::TiqueGpu => return self.sondar(),
            Message::Surface(a) => return tarefa_de_superficie(a),
            Message::LeuMaquina(e) => {
                self.lendo_maquina = false;
                self.estado_maquina = e;
            }
            Message::MaquinaAplicada(e) => {
                self.aplicando_maquina = false;
                self.estado_maquina = e;
            }
            Message::EscolherCurva(perfil, curva) => {
                self.trocando_curva = Some(curva);
                let m = self.maquina.clone();
                return cosmic::task::future(async move {
                    let (estado, erro) = maquina::escolher_curva(&m, perfil, curva).await;
                    Message::CurvaTrocada(estado, erro)
                });
            }
            Message::CurvaTrocada(e, erro) => {
                self.trocando_curva = None;
                self.estado_maquina = e;
                self.erro = erro;
            }
            Message::Gpu(g) => {
                self.sondando = false;
                self.gpu = Some(g);
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        let mut fios = vec![cosmic::iced::time::every(PASSO_LEITURA).map(|_| Message::Tique)];
        if self.popup.is_some() {
            fios.push(cosmic::iced::time::every(PASSO_GPU).map(|_| Message::TiqueGpu));
        }
        Subscription::batch(fios)
    }

    fn view(&self) -> Element<'_, Message> {
        let botao = self
            .core
            .applet
            .icon_button_from_handle(self.arte(arte_do_perfil(self.perfil)))
            .on_press_down(Message::AbreFecha);
        let dica = match self.perfil {
            Some(p) => p.nome(),
            None => "Modo performance",
        };
        self.core
            .applet
            .applet_tooltip(botao, dica, self.popup.is_some(), Message::Surface, None)
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Message> {
        let mut conteudo: Column<'_, Message, cosmic::Theme> = Column::new().push(self.bloco_perfis());
        if let Some(e) = &self.erro {
            conteudo = conteudo.push(padded_control(text::caption(e.clone())));
        }
        if let Some(v) = self.bloco_ventoinhas() {
            conteudo = conteudo.push(padded_control(divider::horizontal::default())).push(v);
        }
        if let Some(g) = self.bloco_grafico() {
            conteudo = conteudo.push(padded_control(divider::horizontal::default())).push(g);
        }
        if let Some(g) = self.bloco_gpu() {
            conteudo = conteudo.push(padded_control(divider::horizontal::default())).push(g);
        }
        if let Some(m) = self.bloco_maquina() {
            conteudo = conteudo.push(padded_control(divider::horizontal::default())).push(m);
        }
        self.core
            .applet
            .popup_container(conteudo.padding([8, 0]))
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn system_theme_update(
        &mut self,
        _keys: &[&'static str],
        novo: &cosmic::cosmic_theme::Theme,
    ) -> Task<Action<Self::Message>> {
        self.aplicar_tema(novo.is_dark, false)
    }

    fn system_theme_mode_update(
        &mut self,
        _keys: &[&'static str],
        modo: &cosmic::cosmic_theme::ThemeMode,
    ) -> Task<Action<Self::Message>> {
        self.aplicar_tema(modo.is_dark, false)
    }
}

impl Applet {
    fn aplicar_tema(&self, escuro: bool, antes: bool) -> Task<Action<Message>> {
        match self.tema.cosmic(escuro) {
            Some(t) => cosmic::command::set_theme(t),
            None if antes => cosmic::command::set_theme(self.core.system_theme().clone()),
            None => Task::none(),
        }
    }

    fn reler_tema(&mut self) -> Task<Action<Message>> {
        self.artes = artes_do_tema();
        let novo = Tema::load(ID);
        if novo == self.tema {
            return Task::none();
        }
        let antes = self.tema.cosmic(true).is_some();
        self.tema = novo;
        self.aplicar_tema(cosmic::theme::active().cosmic().is_dark, antes)
    }

    fn abre_fecha(&mut self) -> Task<Action<Message>> {
        if let Some(popup) = self.popup.take() {
            self.confirmar = None;
            return tarefa_de_superficie(destroy_popup(popup));
        }
        let Some(pai) = self.core.main_window_id() else {
            eprintln!("meowsystem-performance: sem janela principal — popup não abre");
            return Task::none();
        };
        let abrir = tarefa_de_superficie(app_popup::<Applet>(
            |_| Default::default(),
            move |estado: &mut Applet| {
                let popup = Id::unique();
                let mut ajustes = estado.core.applet.get_popup_settings(pai, popup, None, None, None);
                ajustes.positioner.size_limits = Limits::NONE
                    .max_width(420.0)
                    .min_width(360.0)
                    .min_height(120.0)
                    .max_height(1080.0);
                estado.popup = Some(popup);
                ajustes
            },
            None,
        ));
        let cores = self.reler_tema();
        Task::batch([cores, abrir, self.ler(), self.ler_maquina(), self.sondar()])
    }
}

fn tarefa_de_superficie(acao: cosmic::surface::Action) -> Task<Action<Message>> {
    cosmic::task::message(cosmic::Action::Cosmic(cosmic::app::Action::Surface(acao)))
}

/// `--estado` imprime o que o applet leria e sai. Só lê: não troca nada.
fn imprimir_estado() {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => return eprintln!("meowsystem-performance: {e}"),
    };
    let l = rt.block_on(energia::ler(&System76::default()));
    match l.perfil {
        Ok(p) => println!("perfil: {}", p.nome()),
        Err(e) => println!("perfil: erro: {e}"),
    }
    let sys = Path::new(SYS);
    println!("placa: {}", sistema::perfil_da_placa(sys).as_deref().map_or("-".into(), modelo::nome_do_perfil_da_placa));
    println!("modo gráfico: {}", l.grafico.map_or("-", ModoGrafico::nome));
    println!("módulo nvidia: {}", if sistema::modulo_nvidia_carregado(sys) { "carregado" } else { "fora" });
    let gpu = match sistema::sondar_gpu(sys, sistema::nvidia_smi) {
        EstadoGpu::Desligada => "desligada".to_string(),
        EstadoGpu::Dormindo => "dormindo".to_string(),
        EstadoGpu::SemResposta => "sem resposta".to_string(),
        EstadoGpu::Ativa(g) => format!("{} · {} · persistência {:?}", g.nome, modelo::resumo_da_gpu(&g), g.persistencia),
    };
    println!("gpu: {gpu}");
}

fn main() -> cosmic::iced::Result {
    if std::env::args().any(|a| a == "--estado") {
        imprimir_estado();
        return Ok(());
    }
    cosmic::applet::run::<Applet>(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_padrao_de_quem_nao_tem_pack_tem_o_nome_que_o_applet_pede_ao_tema() {
        let pasta = Path::new(env!("CARGO_MANIFEST_DIR")).join("data").join("icones");
        for a in Arte::TODAS {
            let arquivo = pasta.join(format!("{}.svg", a.icone()));
            let texto = std::fs::read(&arquivo).unwrap_or_default();
            assert!(!texto.is_empty(), "{}", arquivo.display());
            assert_eq!(texto, arte_embutida(a), "{}", arquivo.display());
        }
    }

    #[test]
    fn com_o_nome_no_tema_vale_o_do_tema_e_sem_ele_o_embutido() {
        let raiz = std::env::temp_dir().join(format!("performance-tema-{}", std::process::id()));
        let hicolor = raiz.join("icons").join("hicolor");
        let status = hicolor.join("scalable").join("status");
        std::fs::create_dir_all(&status).unwrap();
        std::fs::write(
            hicolor.join("index.theme"),
            "[Icon Theme]\nName=Hicolor\nDirectories=scalable/status\n\n[scalable/status]\nSize=16\nMinSize=8\nMaxSize=512\nType=Scalable\n",
        )
        .unwrap();
        let do_tema = status.join("performance-gpu-symbolic.svg");
        std::fs::write(&do_tema, ARTE_GPU).unwrap();
        unsafe {
            std::env::set_var("XDG_DATA_DIRS", &raiz);
            std::env::set_var("XDG_DATA_HOME", raiz.join("casa"));
        }
        let origem = |a: Arte| match arte_do_tema(a).data {
            icon::Data::Svg(h) => match h.data() {
                cosmic::iced::core::svg::Data::Path(p) => Some(p.clone()),
                cosmic::iced::core::svg::Data::Bytes(b) => {
                    assert_eq!(&b[..], arte_embutida(a), "{a:?}");
                    None
                }
            },
            icon::Data::Image(_) => panic!("{a:?}"),
        };
        assert_eq!(origem(Arte::Gpu), Some(do_tema));
        assert_eq!(origem(Arte::Grafico), None);
        assert!(Arte::TODAS.iter().enumerate().all(|(i, a)| *a as usize == i));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[test]
    fn o_perfil_pede_o_desenho_do_proprio_nome() {
        assert_eq!(arte_do_perfil(Some(Perfil::Desempenho)).icone(), "performance-desempenho-symbolic");
        assert_eq!(arte_do_perfil(Some(Perfil::Economia)).icone(), "performance-economia-symbolic");
        assert_eq!(arte_do_perfil(Some(Perfil::Equilibrado)).icone(), "performance-equilibrado-symbolic");
        assert_eq!(arte_do_perfil(None).icone(), "performance-equilibrado-symbolic");
    }
}
